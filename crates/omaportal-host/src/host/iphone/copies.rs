//! What somebody copies at the phone can be pasted at the viewer, for as long as its window
//! is open there.
use super::{
    board::{self, Board},
    broke,
    phone::Phone,
};
use crate::protocol::{
    MAX_TRANSFER,
    wire::{KEPT, KEPT_HERE, KEPT_NOTHING, KEPT_TOO_LARGE},
};
use anyhow::Result;
use idevice::{core_device::PasteboardItem, notification_proxy::NotificationProxyClient};
use std::{mem, ptr};
use tokio::{
    sync::{Mutex, Notify},
    task::{JoinHandle, spawn_blocking},
};

/// The viewer wants to have them.
pub static WANTED: Notify = Notify::const_new();

/// Everything on the phone hears this after each change. The clipboard itself would tell, too,
/// but only once it has read all of what is new. For a note, that takes a minute.
const CHANGED: &str = "com.apple.pasteboard.notify.changed";

/// Sends each of them, until the connection breaks.
pub async fn share(phone: &mut Phone, board: &Mutex<Board>) -> Result<()> {
    WANTED.notified().await;
    let done = async {
        // A locked phone says that nothing is there.
        phone.lock().await?.opened().await?;
        follow(phone.service().await?, board, send).await
    };
    match done.await {
        Err(e) if !broke(&e) => {
            eprintln!("The iPhone’s clipboard stays there: {e:#}");
            Ok(())
        }
        done => done,
    }
}

/// What a viewer gets, or why it gets nothing.
type Copy = Result<Vec<u8>, u8>;

/// It may have to wait there until the one before is on its way.
fn send(copy: Copy, change: u32) -> JoinHandle<()> {
    spawn_blocking(move || match copy {
        Ok(packet) => crate::host::clipboard(&packet, change, false),
        Err(why) => {
            let [a, b, c, d] = change.to_be_bytes();
            crate::host::record(KEPT, &[why, a, b, c, d]);
        }
    })
}

async fn follow<T: Future>(
    mut news: NotificationProxyClient,
    board: &Mutex<Board>,
    mut send: impl FnMut(Copy, u32) -> T,
) -> Result<()> {
    news.observe_notification(CHANGED).await?;
    let there = board.lock().await.look().await.ok();
    if there.as_ref().is_some_and(|there| there.items.is_empty()) {
        // What the viewer once got from here is only there now.
        send(Err(KEPT_NOTHING), 0).await;
    }
    let mut last = there.and_then(|there| there.change_count);
    loop {
        news.receive_notification().await?;
        match newest(board, &mut last).await {
            Ok(Some((copy, change))) => drop(send(copy, change).await),
            Ok(None) => {}
            Err(e) if broke(&e) => return Err(e),
            Err(e) if board::is_visitor(&e) => {}
            // It is newer than what the viewer has, and the next one may work.
            Err(e) => {
                eprintln!("A copy stays on the iPhone: {e:#}");
                send(Err(KEPT_HERE), 0).await;
            }
        }
    }
}

/// What is there and its number, unless the viewer has it already.
async fn newest(board: &Mutex<Board>, last: &mut Option<i64>) -> Result<Option<(Copy, u32)>> {
    let mut board = board.lock().await;
    let there = board.look().await?;
    // Apps may empty it before they fill it.
    if there.items.is_empty() || there.change_count == *last || board.is_own(&there) {
        return Ok(None);
    }
    *last = there.change_count;
    let copy = packet(&board.read(there).await?, &format!("Photo {}", now()));
    Ok(Some((copy, last.unwrap_or_default() as u32)))
}

/// As a part of a name, such as 2026-12-30 18.05.12.
fn now() -> String {
    let mut text = [0_u8; 32];
    let length = unsafe {
        let time = libc::time(ptr::null_mut());
        let mut here = mem::zeroed();
        libc::localtime_r(&time, &mut here);
        let format = c"%Y-%m-%d %H.%M.%S";
        libc::strftime(text.as_mut_ptr().cast(), text.len(), format.as_ptr(), &here)
    };
    String::from_utf8_lossy(&text[..length]).into()
}

/// Pictures go as files with this name, exactly as the phone gives them.
fn packet(items: &[PasteboardItem], name: &str) -> Copy {
    let pictures = items.iter().map(board::picture).collect::<Option<Vec<_>>>();
    let packet = match pictures {
        Some(pictures) => {
            let mut packet = vec![b'F'];
            for (i, (ending, bytes)) in pictures.iter().enumerate() {
                let name = match pictures.len() {
                    1 => format!("{name}.{ending}"),
                    _ => format!("{name} {}.{ending}", i + 1),
                };
                packet.extend((name.len() as u16).to_be_bytes());
                packet.extend((bytes.len() as u32).to_be_bytes());
                packet.extend(name.as_bytes());
                packet.extend(*bytes);
            }
            packet
        }
        None => {
            let text = items.iter().find_map(board::words).ok_or(KEPT_HERE)?;
            [b"T", text.as_bytes()].concat()
        }
    };
    if packet.len() > MAX_TRANSFER || items.len() > 64 {
        return Err(KEPT_TOO_LARGE);
    }
    Ok(packet)
}

#[cfg(test)]
mod tests {
    use super::{
        super::board::{
            self,
            tests::{Played, item},
        },
        *,
    };
    use omaportal_session::transfer::unpack;
    use std::{cell::RefCell, future::ready, time::Duration};
    use tokio::time::timeout;

    #[tokio::test]
    async fn only_what_the_phone_copies_goes_over() {
        let text = |text: &str| vec![("public.utf8-plain-text".to_string(), text.into())];
        let phone = Played::default();
        phone.copy(&[text("from before")]);
        let board = Mutex::new(phone.board().await);
        let sent = RefCell::new(vec![]);
        let news = phone.news();
        let follow = follow(news, &board, |copy, change| {
            sent.borrow_mut().push((copy, change));
            ready(())
        });
        let work = async {
            phone.rest().await;
            // Somebody types over there, and then the phone gets back what it had.
            let before = board.lock().await.things().await.unwrap().unwrap();
            let typed = [board::text("typed")];
            board.lock().await.write(&typed).await.unwrap();
            phone.rest().await;
            board.lock().await.give_back(&before).await.unwrap();
            phone.rest().await;
            phone.copy(&[]);
            phone.rest().await;
            phone.copy(&[text("new")]);
            phone.rest().await;
            // It says so again, for no reason.
            phone.tell();
            phone.rest().await;
            phone.fail();
            phone.copy(&[text("lost")]);
            phone.rest().await;
            phone.copy_secretly("org.nspasteboard.ConcealedType");
            phone.rest().await;
            phone.copy_secretly("com.apple.is-remote-clipboard");
            phone.rest().await;
            phone.copy(&[vec![("com.apple.quicktime-movie".into(), vec![0])]]);
            phone.rest().await;
            phone.copy(&[text("last")]);
            phone.rest().await;
        };
        let end = Duration::from_secs(5);
        tokio::select! {
            done = follow => panic!("{done:?}"),
            done = timeout(end, work) => done.unwrap(),
        }
        let kept = |change| (Err(KEPT_HERE), change);
        let (new, last) = (Ok(b"Tnew".into()), Ok(b"Tlast".into()));
        let expected = [(new, 5), kept(0), kept(0), kept(9), (last, 10)];
        assert_eq!(sent.take(), expected);
    }

    #[test]
    fn copies_become_what_a_viewer_takes() {
        let packet = |items: &[PasteboardItem]| packet(items, "Photo");
        let text = |text: &'static str| item(&[("public.utf8-plain-text", Some(text.as_bytes()))]);
        let photo = |kind| item(&[(kind, Some(b"photo"))]);
        assert_eq!(packet(&[text("牛奶")]), Ok("T牛奶".into()));
        // A picture of a page comes with its address, and a link with its text.
        let link = ("public.url", Some(&b"https://omarchy.org"[..]));
        let both = item(&[("public.png", Some(b"photo")), link]);
        assert_eq!(
            packet(&[both]),
            Ok(b"F\0\x09\0\0\0\x05Photo.pngphoto".into())
        );
        let words = ("public.utf8-plain-text", Some(&b"Omarchy"[..]));
        assert_eq!(packet(&[item(&[link, words])]), Ok(b"TOmarchy".into()));
        assert_eq!(packet(&[item(&[link])]), Ok(b"Thttps://omarchy.org".into()));

        let several = packet(&[photo("public.jpeg"), photo("public.heic")]).unwrap();
        let expected = [("Photo 1.jpg", &b"photo"[..]), ("Photo 2.heic", b"photo")];
        assert_eq!(unpack(&several[1..]).unwrap(), expected);

        // Many apps copy pictures like this. Few programs open the first of these files.
        let all = [
            "com.apple.uikit.image",
            "public.heic",
            "public.png",
            "public.jpeg",
        ];
        for (kinds, name) in [(4, "Photo.jpg"), (3, "Photo.png"), (2, "Photo.heic")] {
            let all = all[..kinds].iter();
            let all: Vec<_> = all.map(|kind| (*kind, Some(kind.as_bytes()))).collect();
            let packet = packet(&[item(&all)]).unwrap();
            assert_eq!(unpack(&packet[1..]).unwrap()[0].0, name);
        }

        // Neither the space that a picture leaves nor what didn't come along.
        for nothing in [
            text("\u{fffc}\n"),
            item(&[("public.jpeg", None)]),
            item(&[("com.apple.quicktime-movie", None)]),
        ] {
            assert_eq!(packet(&[nothing]), Err(KEPT_HERE));
        }
        assert_eq!(packet(&vec![photo("public.jpeg"); 65]), Err(KEPT_TOO_LARGE));
    }

    #[test]
    fn names_say_when() {
        let now = now();
        let digits = now.replace(|c: char| c.is_ascii_digit(), "0");
        assert_eq!(digits, "0000-00-00 00.00.00");
        assert!(now.as_str() > "2026-12");
    }
}
