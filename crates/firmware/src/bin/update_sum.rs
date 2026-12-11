use std::io::{self, Write};
use std::process::ExitCode;

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (path, reseal) = match args.as_slice() {
        [path] => (path.as_str(), false),
        [path, flag] if flag == "--reseal" => (path.as_str(), true),
        _ => return Err("Usage: fujimod-update-sum UPDATE.DAT [--reseal]".into()),
    };
    let mut source = std::fs::read(path)?;
    let sum = fujimod_firmware::type4_sum(&source)?;
    if reseal {
        fujimod_firmware::reseal_type4_sum(&mut source)?;
        let mut stdout = io::stdout().lock();
        stdout.write_all(&source)?;
        stdout.flush()?;
        return Ok(());
    }
    println!("stored    {:#010x}", sum.stored);
    println!("computed  {:#010x}", sum.computed);
    println!("region    {:#x}..{:#x}", sum.start, sum.start + sum.size);
    println!("matches   {}", sum.matches());
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fujimod-update-sum: {error}");
            ExitCode::FAILURE
        }
    }
}
