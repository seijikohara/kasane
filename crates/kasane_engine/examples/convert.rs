//! 標準入力の読みを 1 行ずつ変換し、文節に区切って表示する。
//!
//! 使い方: `cargo run --release --example convert -- assets/kasane.dict`

use std::{env, error::Error, fs, io, time::Instant};

use kasane_engine::{
    converter::{Converter, Request},
    dictionary::Dictionary,
};

fn main() -> Result<(), Box<dyn Error>> {
    let path = env::args_os().nth(1).ok_or("辞書のファイルを指定する")?;
    let converter = Converter::new(Dictionary::new(fs::read(path)?)?);
    for line in io::stdin().lines() {
        let reading = line?;
        let start = Instant::now();
        let conversion = converter.convert(Request {
            reading: &reading,
            left_context: "",
        });
        let elapsed = start.elapsed();
        let surfaces: Vec<&str> = conversion
            .segments
            .iter()
            .map(|segment| segment.surface.as_str())
            .collect();
        println!("{}  ({elapsed:.0?})", surfaces.join("|"));
        for index in 0..surfaces.len().min(1) {
            let candidates = converter.candidates(
                &conversion.segments,
                index,
                "",
                jiff::ZonedDateTime::now().datetime(),
            );
            let list: Vec<&str> = candidates
                .iter()
                .take(12)
                .map(|candidate| candidate.surface.as_str())
                .collect();
            println!("    {}", list.join(" "));
        }
    }
    Ok(())
}
