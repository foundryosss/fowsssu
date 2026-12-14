use std::error::Error as StdError;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use isoforge_core::{device, job, source, util, Event};

type CliResult = Result<(), Box<dyn StdError>>;

#[derive(Parser)]
#[command(
    name = "isoforge",
    version,
    about = "Write disk images to USB drives: fast, verified, and safe by default."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List drives that are safe to write to (USB and removable)
    List {
        /// Also show internal drives (these are protected unless --allow-internal)
        #[arg(long)]
        all: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Inspect an image without touching any drive
    Info {
        image: PathBuf,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Write an image to a drive, then read it back to verify
    Write {
        /// Image file: .iso, .img, .raw, optionally .gz/.xz/.bz2/.zst
        image: PathBuf,
        /// Whole drive to erase, e.g. /dev/sdb
        target: PathBuf,
        /// Expected SHA-256 of the image. Without it, a sidecar .sha256 file is used if present.
        #[arg(long, value_name = "HEX")]
        sha256: Option<String>,
        /// Do not read the drive back after writing
        #[arg(long)]
        no_verify: bool,
        /// Do not eject the drive when finished
        #[arg(long)]
        no_eject: bool,
        /// Skip the confirmation prompt
        #[arg(short, long)]
        yes: bool,
        /// Allow internal (non-USB) drives
        #[arg(long)]
        allow_internal: bool,
        /// Emit machine-readable JSON events (used by the GUI). Requires --yes.
        #[arg(long)]
        json: bool,
        /// Testing only: write to an ordinary file instead of a drive
        #[arg(long, hide = true)]
        allow_regular_file: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::List { all, json } => cmd_list(all, json),
        Command::Info { image, json } => cmd_info(&image, json),
        Command::Write {
            image,
            target,
            sha256,
            no_verify,
            no_eject,
            yes,
            allow_internal,
            json,
            allow_regular_file,
        } => cmd_write(WriteArgs {
            image,
            target,
            sha256,
            verify: !no_verify,
            eject: !no_eject,
            yes,
            allow_internal,
            json,
            allow_regular_file,
        }),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("isoforge: error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_list(all: bool, json: bool) -> CliResult {
    let disks: Vec<_> = device::list_disks()?
        .into_iter()
        .filter(|d| all || d.is_removable_or_usb())
        .collect();

    if json {
        println!("{}", serde_json::to_string_pretty(&disks)?);
        return Ok(());
    }
    if disks.is_empty() {
        println!("No removable drives found. Plug one in, or use --all to list internal disks.");
        return Ok(());
    }
    println!(
        "{:<12} {:<30} {:>10}  {:<10} KIND",
        "DEVICE", "DRIVE", "SIZE", "STATUS"
    );
    for d in &disks {
        let status = if !d.protected_reasons.is_empty() {
            "protected"
        } else if d.read_only {
            "read-only"
        } else if d.size_bytes == 0 {
            "no media"
        } else {
            "ready"
        };
        let kind = if d.usb {
            "USB"
        } else if d.removable {
            "removable"
        } else {
            "internal"
        };
        println!(
            "{:<12} {:<30} {:>10}  {:<10} {}",
            d.path.display(),
            truncate(&d.display_name(), 30),
            util::human_bytes(d.size_bytes),
            status,
            kind
        );
        for reason in &d.protected_reasons {
            println!("             ! {reason}");
        }
    }
    Ok(())
}

fn cmd_info(image: &std::path::Path, json: bool) -> CliResult {
    let info = source::inspect(image)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&info)?);
    } else {
        println!("File        : {}", info.path.display());
        println!("Format      : {}", info.describe());
        println!("File size   : {}", util::human_bytes(info.file_size));
        match info.raw_size {
            Some(s) => println!("Written size: {}", util::human_bytes(s)),
            None => println!("Written size: unknown until decompressed"),
        }
    }
    Ok(())
}

struct WriteArgs {
    image: PathBuf,
    target: PathBuf,
    sha256: Option<String>,
    verify: bool,
    eject: bool,
    yes: bool,
    allow_internal: bool,
    json: bool,
    allow_regular_file: bool,
}

fn cmd_write(a: WriteArgs) -> CliResult {
    let options = job::Options {
        verify: a.verify,
        eject: a.eject,
        allow_internal: a.allow_internal,
        allow_regular_file: a.allow_regular_file,
        expected_sha256: a.sha256,
    };
    let plan = job::preflight(&a.image, &a.target, options)?;

    if plan.disk.is_some() && unsafe { libc::geteuid() } != 0 {
        return Err(
            "writing to a drive needs root. Run with sudo, or use isoforge-gui, which asks for permission itself."
                .into(),
        );
    }

    if a.json && !a.yes {
        return Err("--json needs --yes, because it cannot prompt".into());
    }
    if !a.json {
        print_plan(&plan);
    }
    if !a.yes {
        confirm(&plan)?;
    }

    let mut printer = Printer::new(a.json);
    match job::execute(&plan, &mut |e| printer.handle(e)) {
        Ok(out) => {
            printer.finish();
            if !a.json {
                let check = if out.verified {
                    "verified by reading the drive back"
                } else {
                    "NOT verified"
                };
                println!("Done: wrote {} ({check}).", util::human_bytes(out.bytes));
                println!("SHA-256: {}", out.sha256);
            }
            Ok(())
        }
        Err(e) => {
            printer.finish();
            if a.json {
                let ev = Event::Error {
                    message: e.to_string(),
                };
                println!("{}", serde_json::to_string(&ev).unwrap_or_default());
            }
            Err(Box::new(e))
        }
    }
}

fn print_plan(plan: &job::Plan) {
    let img = &plan.image;
    println!(
        "Image    : {} — {}, {}",
        img.path.display(),
        img.describe(),
        util::human_bytes(img.file_size)
    );
    match &plan.disk {
        Some(d) => println!(
            "Target   : {} — {} ({})",
            d.path.display(),
            d.display_name(),
            util::human_bytes(d.size_bytes)
        ),
        None => println!(
            "Target   : {} (regular file, test mode)",
            plan.target.display()
        ),
    }
    match (&plan.expected_sha256, &plan.checksum_source) {
        (Some(_), Some(src)) => println!(
            "Checksum : found in {} — the image is checked before anything is erased",
            src.display()
        ),
        (Some(_), None) => println!(
            "Checksum : supplied with --sha256 — the image is checked before anything is erased"
        ),
        _ => println!(
            "Checksum : none. Tip: pass --sha256 or keep a .sha256 file next to the image."
        ),
    }
    println!(
        "Verify   : {}",
        if plan.options.verify {
            "read back and compared after writing"
        } else {
            "disabled (--no-verify)"
        }
    );
    println!();
}

fn confirm(plan: &job::Plan) -> CliResult {
    let Some(disk) = &plan.disk else {
        return Ok(());
    };
    eprint!(
        "ALL DATA on {} ({}, {}) will be erased.\nType '{}' to continue: ",
        disk.path.display(),
        disk.display_name(),
        util::human_bytes(disk.size_bytes),
        disk.name
    );
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    if line.trim() != disk.name {
        return Err("confirmation did not match. Nothing was written.".into());
    }
    Ok(())
}

/// Renders events for a terminal, or as JSON lines when `json` is set.
struct Printer {
    json: bool,
    mid_line: bool,
    last_bucket: i64,
}

impl Printer {
    fn new(json: bool) -> Self {
        Self {
            json,
            mid_line: false,
            last_bucket: -1,
        }
    }

    fn handle(&mut self, e: Event) {
        if self.json {
            // Never panic here: if the GUI closes its pipe mid-write, the write
            // must still run to completion, so a broken pipe is ignored.
            if let Ok(s) = serde_json::to_string(&e) {
                let _ = writeln!(io::stdout().lock(), "{s}");
            }
            return;
        }
        match e {
            Event::Phase { phase } => {
                self.finish();
                self.last_bucket = -1;
                println!("==> {}", phase.label());
            }
            Event::Progress {
                phase,
                done,
                total,
                bytes_per_sec,
            } => {
                // Throttle redraws to whole percentages.
                let bucket = (done * 100)
                    .checked_div(total)
                    .map_or((done >> 24) as i64, |pct| pct as i64);
                if bucket == self.last_bucket {
                    return;
                }
                self.last_bucket = bucket;
                let _ = phase;
                let line = if let Some(pct) = (done * 100).checked_div(total) {
                    let filled = (pct as usize * 30) / 100;
                    let eta = if bytes_per_sec > 0 && total > done {
                        format_eta((total - done) / bytes_per_sec)
                    } else {
                        "--:--".to_string()
                    };
                    format!(
                        "\r  [{}{}] {:>3}%  {}  ETA {}  ",
                        "#".repeat(filled),
                        "-".repeat(30 - filled),
                        pct,
                        util::human_rate(bytes_per_sec),
                        eta
                    )
                } else {
                    format!(
                        "\r  {}  {}  ",
                        util::human_bytes(done),
                        util::human_rate(bytes_per_sec)
                    )
                };
                print!("{line}");
                let _ = io::stdout().flush();
                self.mid_line = true;
            }
            Event::Log { message } => {
                self.finish();
                println!("  - {message}");
            }
            Event::Done { .. } => self.finish(),
            Event::Error { message } => {
                self.finish();
                eprintln!("  ! {message}");
            }
        }
    }

    fn finish(&mut self) {
        if self.mid_line {
            println!();
            self.mid_line = false;
        }
    }
}

fn format_eta(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max - 1).collect();
        out.push('…');
        out
    }
}
