//! Terminal presentation for ambiguous installer network selection.
use crate::Result;
use std::io::{BufRead, Write};

pub fn select(
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    choices: &[String],
) -> Result<usize> {
    writeln!(output, "Choose the home LAN your parent device uses:")?;
    for (index, choice) in choices.iter().enumerate() {
        writeln!(output, "{}. {choice}", index + 1)?;
    }
    write!(output, "Network number: ")?;
    output.flush()?;
    let mut line = String::new();
    std::io::Read::take(&mut *input, 128).read_line(&mut line)?;
    let index = line
        .trim()
        .parse::<usize>()?
        .checked_sub(1)
        .ok_or("Invalid network selection")?;
    if index >= choices.len() {
        return Err("Invalid network selection".into());
    }
    Ok(index)
}
