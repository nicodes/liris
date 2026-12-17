use std::{
    io::{self, BufReader, BufWriter, Read, Write},
    sync::{Arc, LazyLock},
};

use http_body_util::{BodyExt, Full};
use hyper::{
    Request, StatusCode,
    body::Bytes,
    header::{CONTENT_LENGTH, HOST, HeaderMap, HeaderName, HeaderValue, ORIGIN},
};
use serde::{Deserialize, Serialize};

use super::{ApiError, ApiResult, Reply, Studio, Transport, dispatch, single_header};

const ORIGIN_VALUE: &str = "liris-studio://editor";
const REQUEST_HEADER_LIMIT: usize = 32 * 1024;
const REQUEST_BODY_LIMIT: usize = 64 * 1024 * 1024;
const RESPONSE_BODY_LIMIT: usize = 128 * 1024 * 1024;
const TARGET_LIMIT: usize = 4096;
static DESKTOP_INDEX: LazyLock<Bytes> = LazyLock::new(|| {
    let html = include_str!("../../studio/index.html");
    // The sprite contains names also used as IDs by the editor, including "layers".
    let icons =
        include_str!("../../studio/icons.svg").replace(" id=\"", " id=\"liris-studio-icon-");
    Bytes::from(html.replacen("<body>", &format!(
        "<body><div aria-hidden=\"true\" style=\"position:absolute;width:0;height:0;overflow:hidden\">{icons}</div>"
    ), 1))
});

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestFrame {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

#[derive(Serialize)]
struct ResponseFrame<'a> {
    status: u16,
    headers: Vec<(&'a str, &'a str)>,
}

pub(super) fn permitted(headers: &HeaderMap, mutates: bool) -> bool {
    single_header(headers, HOST) == Ok(Some("editor"))
        && match single_header(headers, ORIGIN) {
            Ok(None) => !mutates,
            Ok(Some(origin)) => origin == ORIGIN_VALUE,
            Err(()) => false,
        }
}

impl RequestFrame {
    fn into_request(self, body: Bytes) -> ApiResult<Request<Full<Bytes>>> {
        if !matches!(self.method.as_str(), "GET" | "POST")
            || (self.method == "GET" && !body.is_empty())
            || self.target.len() > TARGET_LIMIT
            || !self.target.starts_with('/')
            || self.target.starts_with("//")
            || self.target.contains(['\\', '#'])
            || self.headers.len() > 12
        {
            return Err(ApiError::invalid("Invalid Studio desktop request"));
        }
        let mut request = Request::builder()
            .method(self.method.as_str())
            .uri(self.target)
            .header(HOST, "editor")
            .header(CONTENT_LENGTH, body.len())
            .body(Full::new(body))
            .map_err(|_| ApiError::invalid("Invalid Studio desktop request target"))?;
        for (name, value) in self.headers {
            if !matches!(
                name.as_str(),
                "origin"
                    | "content-type"
                    | "if-none-match"
                    | "x-liris-filename"
                    | "x-liris-axes"
                    | "x-liris-sample"
            ) {
                return Err(ApiError::invalid("Invalid Studio desktop request header"));
            }
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| ApiError::invalid("Invalid Studio desktop request header"))?;
            let value = HeaderValue::from_str(&value)
                .map_err(|_| ApiError::invalid("Invalid Studio desktop request header"))?;
            if request.headers_mut().insert(name, value).is_some() {
                return Err(ApiError::invalid("Repeated Studio desktop request header"));
            }
        }
        Ok(request)
    }
}

fn read_frame(reader: &mut impl Read) -> io::Result<Option<(Vec<u8>, Bytes)>> {
    let mut prefix = [0; 8];
    loop {
        match reader.read(&mut prefix[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(reason) if reason.kind() == io::ErrorKind::Interrupted => {}
            Err(reason) => return Err(reason),
        }
    }
    reader.read_exact(&mut prefix[1..])?;
    let header_len = u32::from_be_bytes(prefix[..4].try_into().unwrap()) as usize;
    let body_len = u32::from_be_bytes(prefix[4..].try_into().unwrap()) as usize;
    if !(1..=REQUEST_HEADER_LIMIT).contains(&header_len) || body_len > REQUEST_BODY_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Oversized Studio desktop frame",
        ));
    }
    let mut header = vec![0; header_len];
    reader.read_exact(&mut header)?;
    let mut body = vec![0; body_len];
    reader.read_exact(&mut body)?;
    Ok(Some((header, Bytes::from(body))))
}

async fn reply_frame(studio: Arc<Studio>, header: &[u8], body: Bytes) -> (Vec<u8>, Bytes) {
    let parsed = serde_json::from_slice::<RequestFrame>(header)
        .map_err(|_| ApiError::invalid("Invalid Studio desktop request metadata"))
        .and_then(|header| header.into_request(body));
    let response = match parsed {
        Ok(request) => dispatch(studio, request, Transport::Desktop).await,
        Err(error) => Err(error),
    }
    .unwrap_or_else(ApiError::into_reply);
    let response = encode_reply(response).await;
    match response {
        (header, body)
            if header.len() <= REQUEST_HEADER_LIMIT && body.len() <= RESPONSE_BODY_LIMIT =>
        {
            (header, body)
        }
        _ => {
            encode_reply(
                ApiError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Studio desktop output exceeds its size limit",
                )
                .into_reply(),
            )
            .await
        }
    }
}

async fn encode_reply(reply: Reply) -> (Vec<u8>, Bytes) {
    let (parts, body) = reply.into_parts();
    let header = serde_json::to_vec(&ResponseFrame {
        status: parts.status.as_u16(),
        headers: parts
            .headers
            .iter()
            .filter_map(|(name, value)| value.to_str().ok().map(|value| (name.as_str(), value)))
            .collect(),
    })
    .expect("serialize Studio desktop response metadata");
    let body = body
        .collect()
        .await
        .expect("infallible Studio response body")
        .to_bytes();
    // Chromium does not consistently resolve external SVG symbol uses on custom schemes.
    let body = if body.as_ref() == super::INDEX {
        DESKTOP_INDEX.clone()
    } else {
        body
    };
    (header, body)
}

pub(super) fn serve(studio: Studio, runtime: &tokio::runtime::Runtime) -> io::Result<()> {
    let studio = Arc::new(studio);
    let mut reader = BufReader::new(io::stdin().lock());
    let mut writer = BufWriter::new(io::stdout().lock());
    while let Some((header, body)) = read_frame(&mut reader)? {
        let (head, data) = runtime.block_on(reply_frame(Arc::clone(&studio), &header, body));
        writer.write_all(&(head.len() as u32).to_be_bytes())?;
        writer.write_all(&(data.len() as u32).to_be_bytes())?;
        writer.write_all(&head)?;
        writer.write_all(&data)?;
        writer.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_sprite_symbols_do_not_shadow_editor_ids() {
        let desktop = std::str::from_utf8(&DESKTOP_INDEX).unwrap();
        let editor = std::str::from_utf8(super::super::INDEX).unwrap();
        assert!(desktop.contains("id=\"liris-studio-icon-layers\""));
        assert_eq!(
            desktop.matches("id=\"layers\"").count(),
            editor.matches("id=\"layers\"").count()
        );
    }

    #[test]
    fn frame_reader_rejects_partial_and_oversized_inputs() {
        assert!(read_frame(&mut &b""[..]).unwrap().is_none());
        assert!(read_frame(&mut &b"1234"[..]).is_err());
        assert!(read_frame(&mut &u64::MAX.to_be_bytes()[..]).is_err());
        let frame = [0, 0, 0, 2, 0, 0, 0, 1, b'{', b'}', b'x'];
        let (header, bytes) = read_frame(&mut &frame[..]).unwrap().unwrap();
        assert_eq!(header, b"{}");
        assert_eq!(bytes.as_ref(), b"x");
    }

    #[test]
    fn desktop_requests_only_admit_relative_editor_requests() {
        let make = |method: &str, target: &str, origin: &str| {
            RequestFrame {
                method: method.into(),
                target: target.into(),
                headers: vec![("origin".into(), origin.into())],
            }
            .into_request(Bytes::new())
        };
        for forbidden in [
            "//example.test/app",
            "https://example.test/app",
            "/\\outside",
            "/app#fragment",
        ] {
            assert!(make("GET", forbidden, ORIGIN_VALUE).is_err());
        }
        assert!(make("PUT", "/state", ORIGIN_VALUE).is_err());
        let request = make("POST", "/apply", "https://example.test")
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert!(!permitted(request.headers(), true));
        let request = make("POST", "/apply", ORIGIN_VALUE)
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert!(permitted(request.headers(), true));
    }
}
