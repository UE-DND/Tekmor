#![forbid(unsafe_code)]

mod args;
mod commands;
mod output;
mod serial;
mod target;

use args::{Cli, Command, LangArg};
use clap::{CommandFactory, Parser};
use ochetos_core::cli_support::install_cancel_handler;
use ochetos_core::command_runner::CancelToken;
use ochetos_core::error::{ErrorCode, OchetosError};
use ochetos_core::l10n;
use output::{CommandFailure, OutputMode, emit_failure, emit_success};
use std::collections::HashSet;
use std::process::ExitCode;

fn collect_value_flags(
    cmd: &clap::Command,
    longs: &mut HashSet<String>,
    shorts: &mut HashSet<char>,
) {
    for arg in cmd.get_arguments() {
        if !arg.is_positional() && arg.get_action().takes_values() {
            if let Some(long) = arg.get_long() {
                longs.insert(format!("--{long}"));
            }
            if let Some(short) = arg.get_short() {
                shorts.insert(short);
            }
        }
    }
    for sub in cmd.get_subcommands() {
        collect_value_flags(sub, longs, shorts);
    }
}

fn parse_lang_value(val: &str) -> LangArg {
    match val {
        "en" => LangArg::En,
        "zh-Hans" | "zh-hans" | "zh" => LangArg::ZhHans,
        _ => LangArg::System,
    }
}

fn detect_preparse_mode_and_lang(raw_args: &[String]) -> (OutputMode, LangArg) {
    let cmd = Cli::command();
    let mut value_longs = HashSet::new();
    let mut value_shorts = HashSet::new();
    collect_value_flags(&cmd, &mut value_longs, &mut value_shorts);

    let mut mode = OutputMode::Human;
    let mut lang = LangArg::System;
    let mut iter = raw_args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        match arg.as_str() {
            "--json" => mode = OutputMode::Json,
            "--jsonl" => mode = OutputMode::Jsonl,
            "--lang" => {
                if let Some(val) = iter.next() {
                    lang = parse_lang_value(val);
                }
            }
            _ => {
                if let Some(val) = arg.strip_prefix("--lang=") {
                    lang = parse_lang_value(val);
                } else if value_longs.contains(arg) {
                    let _ = iter.next();
                } else if arg.len() == 2
                    && let Some(short) = arg.strip_prefix('-').and_then(|s| s.chars().next())
                    && value_shorts.contains(&short)
                {
                    let _ = iter.next();
                }
            }
        }
    }
    (mode, lang)
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().collect();
    let (pre_mode, pre_lang) = detect_preparse_mode_and_lang(&raw_args);
    l10n::set_language(pre_lang.to_app_language());

    let cli = match Cli::try_parse_from(&raw_args) {
        Ok(parsed) => parsed,
        Err(err) => {
            if matches!(
                err.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) {
                let _ = err.print();
                return ExitCode::SUCCESS;
            }
            if pre_mode.is_structured() {
                let failure = CommandFailure::from_error(OchetosError::coded_msg(
                    ErrorCode::InvalidArgs,
                    err.to_string().trim().to_string(),
                ));
                emit_failure(pre_mode, &failure);
                return ExitCode::from(2);
            }
            let _ = err.print();
            return ExitCode::from(2);
        }
    };

    l10n::set_language(cli.global.lang.to_app_language());
    let mode = if cli.global.json {
        OutputMode::Json
    } else if cli.global.jsonl {
        OutputMode::Jsonl
    } else {
        OutputMode::Human
    };

    let needs_cancel_handler = !cli.global.version
        && matches!(
            cli.command,
            Some(
                Command::Status { .. }
                    | Command::Tools { .. }
                    | Command::Project { .. }
                    | Command::Flash { .. }
                    | Command::Serial { .. }
                    | Command::Cube { .. }
                    | Command::Exec { .. }
            )
        );
    let cancel = CancelToken::new();
    let _cancel_guard = if needs_cancel_handler {
        match install_cancel_handler(cancel.clone()) {
            Ok(guard) => Some(guard),
            Err(err) => {
                let failure = CommandFailure::from_error(err);
                emit_failure(mode, &failure);
                return ExitCode::from(failure.exit_code().clamp(1, 255) as u8);
            }
        }
    } else {
        None
    };

    let result = if cli.global.version {
        commands::version(&cli.global, mode)
    } else {
        match cli.command {
            None => commands::version(&cli.global, mode),
            Some(Command::Status {
                project,
                kind,
                verbose,
            }) => commands::status(
                project.as_deref(),
                kind,
                verbose,
                &cli.global,
                mode,
                &cancel,
            ),
            Some(Command::Devices { action }) => commands::devices(action, mode),
            Some(Command::Tools { action }) => commands::tools(action, &cli.global, mode, &cancel),
            Some(Command::Project { action }) => {
                commands::project(action, &cli.global, mode, &cancel)
            }
            Some(Command::Flash { action }) => commands::flash(action, &cli.global, mode, &cancel),
            Some(Command::Serial { action }) => serial::run(action, &cli.global, mode, &cancel),
            Some(Command::Cube { args }) => commands::cube(&args, &cli.global, mode, &cancel),
            Some(Command::Exec { args }) => commands::exec(&args, &cli.global, mode, &cancel),
            Some(Command::Skill { action }) => commands::skill(action, mode),
        }
    };

    match result {
        Ok((cmd_name, data)) => {
            emit_success(mode, cmd_name, &data);
            ExitCode::SUCCESS
        }
        Err(failure) => {
            emit_failure(mode, &failure);
            ExitCode::from(failure.exit_code().clamp(1, 255) as u8)
        }
    }
}
