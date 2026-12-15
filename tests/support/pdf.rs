use std::io::Write;

pub fn two_pages() -> Vec<u8> {
    let streams = [
        b"BT /F1 12 Tf 54 616 Td (Glacier field notes) Tj ET".as_slice(),
        b"BT /F1 12 Tf 54 616 Td (Moraine survey) Tj ET".as_slice(),
    ];
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 2 /Kids [4 0 R 6 0 R] /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec(),
    ];
    for (index, stream) in streams.into_iter().enumerate() {
        let object = 5 + index * 2;
        bodies.push(format!("<< /Type /Page /Parent 2 0 R /Contents {object} 0 R >>").into_bytes());
        let mut body = format!("<< /Length {} >>\nstream\n", stream.len()).into_bytes();
        body.extend(stream);
        body.extend(b"\nendstream");
        bodies.push(body);
    }
    let mut output = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in bodies.into_iter().enumerate() {
        offsets.push(output.len());
        writeln!(&mut output, "{} 0 obj", index + 1).unwrap();
        output.extend(body);
        output.extend(b"\nendobj\n");
    }
    let xref = output.len();
    let size = offsets.len() + 1;
    write!(&mut output, "xref\n0 {size}\n0000000000 65535 f \n").unwrap();
    for offset in offsets {
        writeln!(&mut output, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        &mut output,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    )
    .unwrap();
    output
}
