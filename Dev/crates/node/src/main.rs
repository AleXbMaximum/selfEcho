//! A selfEcho device without a window. Commands come in on standard input, one per line, and events
//! go out on standard output, so a script or a person can drive it on any machine.

use selfecho_core::api::{
    Content, Conversation, Event, Filter, Here, Listener, Message, Options, Platform, SelfEcho,
    Setup,
};
use std::{io::BufRead, sync::Arc};

const USAGE: &str = "\
selfecho-node --data <dir> --folder <dir> --name <name> [--port <n>] [--no-discovery]

  text <words>            file <path>             list [count]        find <words>
  text-to <device> <words>                        forward <message>   activity
  devices                 nearby                  invite              remove <device>
  join <device> <code>    join-at <ip:port> <code>
  get <hash>              stop <hash>             keep <message>      unkeep <message>
  removed                 put-back <hash>         totals              settings
  file-days <n|never>     folder-limit <bytes|none>
  pause                   start                   network             quit";

struct Print;

impl Listener for Print {
    fn on_event(&self, event: Event) {
        match event {
            Event::Added { messages } => messages.iter().for_each(|m| println!("+ {}", line(m))),
            Event::Changed { messages } => messages.iter().for_each(|m| println!("~ {}", line(m))),
            other => println!("* {other:?}"),
        }
    }
}

fn line(message: &Message) -> String {
    let content = match &message.content {
        Content::Text { text } => format!("{text:?}"),
        Content::File { file } => {
            let here = match &file.here {
                Here::Yes { path } => format!("here at {path}"),
                other => format!("{other:?}"),
            };
            format!(
                "[{} {} {} bytes, {here}, {} other holders]",
                file.hash,
                file.name,
                file.size,
                file.holders.len()
            )
        }
    };
    let kept = if message.kept { ", kept" } else { "" };
    let to = message.to.as_ref().map(|to| format!(" to {}", to.name)).unwrap_or_default();
    format!(
        "{} {} {}{to}: {content}{kept}, waiting for {}",
        message.id,
        message.at_ms,
        message.from_name,
        message.waiting_for.len()
    )
}

struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        eprintln!("{} {}", record.level(), record.args());
    }

    fn flush(&self) {}
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut data, mut folder, mut name) = (None, None, None);
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data = args.next(),
            "--folder" => folder = args.next(),
            "--name" => name = args.next(),
            "--port" => {
                options.port =
                    args.next().and_then(|p| p.parse().ok()).expect("--port takes a number")
            }
            "--no-discovery" => options.discovery = false,
            _ => return eprintln!("{USAGE}"),
        }
    }
    let (Some(data_dir), Some(folder), Some(name)) = (data, folder, name) else {
        return eprintln!("{USAGE}");
    };
    log::set_logger(&Stderr).expect("the first logger");
    log::set_max_level(log::LevelFilter::Debug);

    let platform = if cfg!(windows) { Platform::Windows } else { Platform::Mac };
    let setup = Setup { data_dir, folder, name, platform };
    let device =
        SelfEcho::open_with(setup, Arc::new(Print), options).expect("selfEcho could not open");
    device.start().expect("selfEcho could not start");
    println!("* ready");
    for command in std::io::stdin().lock().lines() {
        let command = command.expect("standard input could not be read");
        let (verb, rest) = command.trim().split_once(' ').unwrap_or((command.trim(), ""));
        if verb == "quit" {
            break;
        }
        if let Err(e) = run(&device, verb, rest.trim()) {
            println!("! {e}");
        }
    }
}

fn run(device: &SelfEcho, verb: &str, rest: &str) -> Result<(), Box<dyn std::error::Error>> {
    let pair = || rest.split_once(' ').ok_or("two words are needed");
    let limit = |none: &str| if rest == none { Ok(None) } else { rest.parse().map(Some) };
    match verb {
        "" => {}
        "text" => drop(device.send_text(rest.into(), None)?),
        "text-to" => drop(device.send_text(pair()?.1.into(), Some(pair()?.0.into()))?),
        "forward" => drop(device.forward(rest.into(), None)?),
        "file" => drop(device.send_file(rest.into(), None, None)?),
        "list" => {
            let count = rest.parse().unwrap_or(20);
            let page = device.messages(Conversation::All, Filter::Everything, None, count)?;
            page.messages.iter().for_each(|m| println!("= {}", line(m)));
            println!("= end, older: {}", page.has_older);
        }
        "find" => device.search(rest.into(), 20)?.iter().for_each(|m| println!("= {}", line(m))),
        "devices" => device.devices()?.iter().for_each(|d| println!("= {d:?}")),
        "nearby" => device.nearby()?.iter().for_each(|n| println!("= {n:?}")),
        "invite" => println!("= {:?}", device.invite()?),
        "remove" => device.remove_device(rest.into())?,
        "join" => println!("= {:?}", device.join(pair()?.0.into(), pair()?.1.into())?),
        "join-at" => println!("= {:?}", device.join_address(pair()?.0.into(), pair()?.1.into())?),
        "get" => device.get_file(rest.into())?,
        "stop" => device.stop_file(rest.into())?,
        "keep" => device.set_kept(rest.into(), true)?,
        "unkeep" => device.set_kept(rest.into(), false)?,
        "removed" => device.removed_files()?.iter().for_each(|f| println!("= {f:?}")),
        "put-back" => device.put_back(rest.into())?,
        "totals" => println!("= {:?}", device.totals()?),
        "activity" => println!("= {:?}", device.activity()?),
        "settings" => println!("= {:?}", device.settings()?),
        "file-days" => {
            let mut settings = device.settings()?;
            settings.file_days = limit("never")?;
            device.change_settings(settings)?;
        }
        "folder-limit" => {
            let mut settings = device.settings()?;
            settings.folder_limit = limit("none")?.map(u64::from);
            device.change_settings(settings)?;
        }
        "pause" => device.pause(),
        "start" => device.start()?,
        "network" => device.network_changed(),
        _ => println!("{USAGE}"),
    }
    Ok(())
}
