// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_cli::args::{parse, Cmd};
use ddc_cli::{cmd, help, run, EXIT_FAILED};

/// Windows gives the main thread 1 MB, less than a command on an open project may need.
const STACK: usize = 16 << 20;

fn main() {
    ddc_model::guard_all_groups();
    match std::thread::Builder::new().name("ddc".into()).stack_size(STACK).spawn(command) {
        Ok(t) => {
            if let Err(p) = t.join() {
                std::panic::resume_unwind(p);
            }
        }
        Err(e) => {
            eprint!("{}", ddc_cli::error_line("start", &e.to_string()));
            std::process::exit(EXIT_FAILED);
        }
    }
}

fn command() {
    let argv: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let p = match parse(&argv) {
        Ok(p) => p,
        Err(e) => {
            eprint!("{}", ddc_cli::error_line("usage", &e.to_string()));
            std::process::exit(EXIT_FAILED);
        }
    };
    let info_text = matches!(p.cmd, Cmd::Info { .. }) && !p.json;
    let (text, code) = match p.cmd {
        Cmd::Help => (help(), 0),
        Cmd::Usage(t) => (t, 0),
        Cmd::Version => (format!("ddc {}\n", env!("CARGO_PKG_VERSION")), 0),
        Cmd::Open { file, exports, force } => {
            let job = cmd::Job {
                id: None,
                file,
                info: false,
                exports,
                force,
                bad: None,
            };
            cmd::open(&job, p.json, p.quiet)
        }
        Cmd::Info { file, verify } => cmd::info(&file, verify, p.json, p.quiet),
        Cmd::Check(a) => ddc_cli::check::run(&a, p.json, p.quiet),
        Cmd::IfcDiff { a, b } => ddc_cli::ifc_diff::run(&a, &b, p.json),
        Cmd::Replay { from, into, after, ignore_access } => ddc_cli::replay::run(&from, &into, after, ignore_access, p.json),
        Cmd::Batch { jobs, force } => cmd::batch(&jobs, force, p.json, p.quiet),
        Cmd::Run(a) => run::run(&a, p.json, p.quiet),
        Cmd::New(a) => ddc_cli::new::run(&a, p.json, p.quiet),
        Cmd::FamilyExport(a) => ddc_cli::family_export::run(&a, p.json),
        Cmd::Deliver(a) => ddc_cli::deliver::run(&a, p.json, p.quiet),
        Cmd::Site(a) => ddc_cli::site::run(&a, p.json, p.quiet),
        Cmd::Material(a) => ddc_cli::material::run(&a, p.json, p.quiet),
        Cmd::AiProfile(a) => ddc_cli::ai_profile::run(&a, p.json, p.quiet),
        #[cfg(feature = "ai")]
        Cmd::Ai(a) => ddc_cli::ai::run(&a, p.json, p.quiet),
        #[cfg(feature = "ai")]
        Cmd::Tool(a) => ddc_cli::tool::run(&a, p.json, p.quiet),
        #[cfg(feature = "ai")]
        Cmd::Serve(a) => ddc_cli::serve::run(&a, p.json, p.quiet),
        #[cfg(feature = "ai")]
        Cmd::Render(a) => ddc_cli::render::run(&a, p.json, p.quiet),
        #[cfg(feature = "ai")]
        Cmd::Mcp(a) => {
            if a.action == ddc_cli::mcp::Action::Stdio {
                // stdout belongs to the protocol: no closing newline of ours
                std::process::exit(ddc_cli::mcp::stdio(&a));
            }
            ddc_cli::mcp::run(&a, p.json, p.quiet)
        }
        #[cfg(feature = "ai")]
        Cmd::AiPhoto(a) => ddc_cli::ai_photo::run(&a, p.json, p.quiet),
        #[cfg(feature = "link")]
        Cmd::Gen(a) => ddc_cli::gen::run(&a, p.json, p.quiet),
        #[cfg(feature = "link")]
        Cmd::Publish(a) => ddc_cli::publish::run(&a, p.json, p.quiet),
    };
    if info_text && code != 0 {
        eprintln!("{}", text.trim_end());
    } else {
        println!("{}", text.trim_end());
    }
    std::process::exit(code);
}
