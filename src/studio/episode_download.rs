use std::{
    io::{self, Read},
    pin::Pin,
    task::{Context, Poll},
};

use http_body_util::BodyExt;
use hyper::{
    body::{Body, Bytes, Frame, SizeHint},
    header::{CONTENT_LENGTH, HeaderValue},
};
use liris::render_queue::episode::DeliveryDownload;
use tokio::sync::{OwnedSemaphorePermit, mpsc};

use super::{ApiError, ApiResult, Reply, attachment};

const BLOCK: usize = 256 * 1024;

struct DownloadBody {
    receiver: mpsc::Receiver<io::Result<Bytes>>,
    remaining: u64,
}

impl Body for DownloadBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        match self.receiver.poll_recv(context) {
            Poll::Ready(Some(Ok(bytes))) => {
                self.remaining = self.remaining.saturating_sub(bytes.len() as u64);
                Poll::Ready(Some(Ok(Frame::data(bytes))))
            }
            Poll::Ready(Some(Err(error))) => Poll::Ready(Some(Err(error))),
            Poll::Ready(None) if self.remaining != 0 => {
                self.remaining = 0;
                Poll::Ready(Some(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Episode download ended early",
                ))))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.remaining)
    }
}

pub(super) fn download_episode(
    download: DeliveryDownload,
    slot: OwnedSemaphorePermit,
) -> ApiResult<Reply> {
    let DeliveryDownload {
        filename,
        bytes,
        file,
        ..
    } = download;
    let mut reply = attachment("video/mp4", Bytes::new(), &filename)?;
    let length = HeaderValue::from_str(&bytes.to_string()).map_err(ApiError::unavailable)?;
    reply.headers_mut().insert(CONTENT_LENGTH, length);
    let (sender, receiver) = mpsc::channel(2);
    std::thread::Builder::new()
        .name("liris-episode-download".into())
        .spawn(move || {
            let _slot = slot;
            let mut source = file.take(bytes);
            while source.limit() != 0 {
                let mut buffer = vec![0; source.limit().min(BLOCK as u64) as usize];
                let sent = match source.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        buffer.truncate(count);
                        sender.blocking_send(Ok(Bytes::from(buffer)))
                    }
                    Err(error) => {
                        let _ = sender.blocking_send(Err(error));
                        break;
                    }
                };
                if sent.is_err() {
                    break;
                }
            }
        })
        .map_err(ApiError::unavailable)?;
    *reply.body_mut() = DownloadBody {
        receiver,
        remaining: bytes,
    }
    .boxed_unsync();
    Ok(reply)
}
