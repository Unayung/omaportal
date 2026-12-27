//! Tries the connection without an iPad: probe machine.json request... [--ask]
use omaportal_ipad::{
    session::{Kind, Session},
    ssh,
};
use std::{
    cell::Cell,
    sync::Arc,
    time::{Duration, Instant},
};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let first = args.next().unwrap_or_default();
    if first == "key" {
        let key = ssh::new_key()?;
        print!("{key}");
        eprintln!("{}", ssh::public_half(&key)?);
        return Ok(());
    }
    let machine: ssh::Machine = serde_json::from_str(&std::fs::read_to_string(first)?)?;
    let request: Vec<_> = args.collect();
    if let Some((_, question)) = request.split_last().filter(|(last, _)| *last == "--ask") {
        let start = Instant::now();
        let answer = ssh::ask(&machine, &question.join(" "))?;
        println!("{} bytes in {:?}", answer.len(), start.elapsed());
        let start = Instant::now();
        ssh::ask(&machine, &question.join(" "))?;
        println!("again in {:?}", start.elapsed());
        return Ok(());
    }
    let session = Arc::new(Session::default());
    let (own, start, frames) = (session.clone(), Instant::now(), Cell::new(0));
    std::thread::spawn({
        let session = session.clone();
        move || {
            std::thread::sleep(Duration::from_secs(5));
            session.close();
        }
    });
    own.run(&machine, &request.join(" "), |event| match event.kind {
        Kind::Frame => {
            session.ack(event.id, 1000);
            frames.set(frames.get() + 1);
            if frames.get() == 1 {
                println!(
                    "{:?} first frame, {} bytes",
                    start.elapsed(),
                    event.data.len()
                );
            }
        }
        Kind::Format | Kind::Cursor | Kind::Audio => {}
        kind => {
            let text = String::from_utf8_lossy(event.data);
            println!("{:?} {kind:?} {} {text}", start.elapsed(), event.time);
        }
    });
    println!("{} frames", frames.get());
    Ok(())
}
