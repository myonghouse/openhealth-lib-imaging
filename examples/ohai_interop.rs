//! TypeScript/Rust protocol fixture for sdk/test/analysis.test.mjs.
use openhealth_imaging::ohai::{encode_result, read_request, Candidate};
use std::io::{self, Write};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let request = read_request(io::stdin().lock())?;
    assert_eq!(request.hu().next(), Some(-14.5));
    let mut mask = [0; 18];
    for i in [0, 14, 17] {
        mask[i] = 1;
    }
    let hit = Candidate {
        position: [2, 1, 2],
        diameter: 8.5,
        score: -0.02,
    };
    io::stdout().write_all(&encode_result(&request.plan, &mask, &[hit])?)?;
    Ok(())
}
