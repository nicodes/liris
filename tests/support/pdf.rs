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
    write_pdf(bodies)
}

pub fn classic_form() -> Vec<u8> {
    let stream = |dict: &str, drawing: &str| {
        format!(
            "<< {dict} /Length {} >>\nstream\n{drawing}\nendstream",
            drawing.len()
        )
        .into_bytes()
    };
    write_pdf(vec![
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [7 0 R 10 0 R 11 0 R] /NeedAppearances false >> >>".to_vec(),
        b"<< /Type /Pages /Count 2 /Kids [3 0 R 5 0 R] /MediaBox [0 0 400 300] /Resources << /Font << /F1 4 0 R >> >> >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Annots [8 0 R 11 0 R] >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /CropBox [10 12 390 288] /Rotate 90 /Contents 14 0 R /Annots [9 0 R 10 0 R] >>".to_vec(),
        stream("", "BT /F1 18 Tf 40 255 Td (Winter field report) Tj ET"),
        b"<< /FT /Tx /T (Observer) /V (Alpine team) /DV (Observer) /MaxLen 30 /Kids [8 0 R 9 0 R] >>".to_vec(),
        b"<< /Type /Annot /Subtype /Widget /Parent 7 0 R /P 3 0 R /Rect [40 157 240 180] /F 4 >>".to_vec(),
        b"<< /Type /Annot /Subtype /Widget /Parent 7 0 R /P 5 0 R /Rect [70 136 250 160] /F 4 >>".to_vec(),
        b"<< /Type /Annot /Subtype /Widget /FT /Btn /T (Checked) /V /Off /AS /Off /AP << /N << /Ready 13 0 R /Off 12 0 R >> >> /P 5 0 R /Rect [60 80 80 100] /F 4 >>".to_vec(),
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (Edition) /V (Sample only) /Ff 1 /P 3 0 R /Rect [40 92 180 115] /F 4 >>".to_vec(),
        stream("/Type /XObject /Subtype /Form /BBox [0 0 20 20]", "0.2 G 1 1 18 18 re S"),
        stream("/Type /XObject /Subtype /Form /BBox [0 0 20 20]", "0.2 G 1 1 18 18 re S 4 10 m 8 5 l 16 15 l S"),
        stream("", "BT /F1 16 Tf 40 240 Td (Observer confirmation) Tj ET"),
    ])
}

fn write_pdf(bodies: Vec<Vec<u8>>) -> Vec<u8> {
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
