use std::{fs, path::Path};

use serde_json::{Value, json};

pub fn recording(project: &Path) -> Value {
    let mut saved: Value = serde_json::from_slice(&fs::read(project).unwrap()).unwrap();
    let recording = json!({
        "id":"take","path":"speech.mp4","sha256":"a".repeat(64),"byte_length":8,
        "duration_us":4_000_000,"width":64,"height":32,"rotation":0,
        "time_base":{"numerator":1,"denominator":24},"fps":{"numerator":24,"denominator":1},
        "video_stream_index":0,"audio":{"stream_index":1,"sample_rate":48000,"channels":2},
    });
    saved["document"]["recordings"] = json!([recording]);
    fs::write(project, serde_json::to_vec(&saved).unwrap()).unwrap();
    json!({"language":"en","segments":[
        {"start":0.25,"end":1.75,"text":"Test the microphone", "speaker":"Host", "language":"en-US", "words":[
            {"word":"Test","start":0.25,"end":0.53,"probability":0.875},
            {"word":"the microphone","start":0.53,"end":1.7,"probability":0.625}
        ]},
        {"start":2.123456,"end":3.25,"text":"Begin the interview"}
    ]})
}
