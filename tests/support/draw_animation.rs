use std::io::{Cursor, Write};

pub const XFL: &str = r##"<DOMDocument xmlns="http://ns.adobe.com/xfl/2008/" width="128" height="72" frameRate="12" backgroundColor="#ffffff">
  <symbols><Include href="Chip.xml"/></symbols>
  <timelines><DOMTimeline name="Signal"><layers>
    <DOMLayer name="Graphic"><frames>
      <DOMFrame index="0" duration="4" tweenType="motion"><elements><DOMSymbolInstance libraryItemName="Chip" loop="loop"><matrix><Matrix tx="12" ty="18"/></matrix></DOMSymbolInstance></elements></DOMFrame>
      <DOMFrame index="4" duration="3"><elements><DOMSymbolInstance libraryItemName="Chip" loop="single frame" firstFrame="1"><matrix><Matrix tx="60" ty="28"/></matrix></DOMSymbolInstance></elements></DOMFrame>
    </frames></DOMLayer>
    <DOMLayer name="Paint"><frames>
      <DOMFrame index="0" duration="3" tweenType="shape"><elements><DOMShape><fills><FillStyle index="1"><SolidColor color="#306070"/></FillStyle></fills><edges><Edge fillStyle1="1" edges="!0 900|400 900|400 1100|0 1100|0 900"/></edges></DOMShape></elements></DOMFrame>
      <DOMFrame index="3" duration="2"><elements><DOMShape><fills><FillStyle index="1"><SolidColor color="#805040"/></FillStyle></fills><edges><Edge fillStyle1="1" edges="!400 940|900 940|900 1180|400 1180|400 940"/></edges></DOMShape></elements></DOMFrame>
      <DOMFrame index="5" duration="2"><elements/></DOMFrame>
    </frames></DOMLayer>
  </layers></DOMTimeline></timelines>
</DOMDocument>"##;

pub const CHIP: &str = r##"<DOMSymbolItem xmlns="http://ns.adobe.com/xfl/2008/" name="Chip" symbolType="graphic"><timeline><DOMTimeline name="Chip"><layers>
<DOMLayer name="Ink"><frames>
<DOMFrame index="0"><elements><DOMShape><fills><FillStyle index="1"><SolidColor color="#b65139"/></FillStyle></fills><edges><Edge fillStyle1="1" edges="!0 0|240 0|240 160|0 160|0 0"/></edges></DOMShape></elements></DOMFrame>
<DOMFrame index="1"><elements><DOMShape><fills><FillStyle index="1"><SolidColor color="#4c8574"/></FillStyle></fills><edges><Edge fillStyle1="1" edges="!0 0|240 0|240 160|0 160|0 0"/></edges></DOMShape></elements></DOMFrame>
</frames></DOMLayer></layers></DOMTimeline></timeline></DOMSymbolItem>"##;

pub const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="96">
  <g transform="translate(15 25)">
    <rect id="badge" width="20" height="14" fill="#3c786d">
      <animate attributeName="opacity" values="1;.4;1" keyTimes="0;.5;1" dur="1s" fill="freeze"/>
    </rect>
    <animateTransform attributeName="transform" type="translate" values="15 25;100 40" dur="1s" fill="freeze"/>
  </g>
</svg>"##;

pub fn archive(invalid: bool) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, source) in [
        ("DOMDocument.xml", XFL),
        (
            if invalid {
                "../Chip.xml"
            } else {
                "LIBRARY/Chip.xml"
            },
            CHIP,
        ),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(source.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
