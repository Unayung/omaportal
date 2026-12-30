//! Writes to the phone's clipboard. Reading is a matter of the library.
use idevice::{
    IdeviceError, ReadWrite, RemoteXpcClient, RsdService,
    core_device::{GENERAL_PASTEBOARD, PasteboardItem, PasteboardPayload},
    xpc,
    xpc::{Dictionary, XPCObject},
};
use std::borrow::Cow;

/// One thing: its kinds, the best one first, and the bytes of each.
pub type Thing = Vec<(String, Vec<u8>)>;

/// What was there, to put it back later. None if a part of it didn't come along.
pub fn things(items: &[PasteboardItem]) -> Option<Vec<Thing>> {
    let bytes = |item: &PasteboardItem, kind: &String| {
        let entry = item.data.iter().find(|entry| entry.uti == *kind)?;
        match &entry.payload {
            PasteboardPayload::Inline(bytes) => Some((kind.clone(), bytes.clone())),
            _ => None,
        }
    };
    let thing = |item: &PasteboardItem| item.types.iter().map(|kind| bytes(item, kind)).collect();
    items.iter().map(thing).collect()
}

pub fn text(text: &str) -> Thing {
    let kinds = ["public.utf8-plain-text", "public.plain-text", "public.text"];
    kinds.map(|kind| (kind.into(), text.into())).into()
}

pub struct Board(RemoteXpcClient<Box<dyn ReadWrite>>);
impl RsdService for Board {
    fn rsd_service_name() -> Cow<'static, str> {
        "com.apple.coredevice.pasteboardservice".into()
    }
    async fn from_stream(stream: Box<dyn ReadWrite>) -> Result<Self, IdeviceError> {
        let mut client = RemoteXpcClient::new(stream).await?;
        client.do_handshake().await?;
        Ok(Self(client))
    }
}
impl Board {
    pub async fn write(&mut self, things: &[Thing]) -> Result<(), IdeviceError> {
        let items = things.iter().map(|thing| {
            let kinds = thing
                .iter()
                .map(|(kind, _)| XPCObject::String(kind.clone()));
            let data = thing.iter().map(|(kind, bytes)| {
                let bytes = XPCObject::Data(bytes.clone());
                (kind.clone(), xpc!({ "data": bytes }))
            });
            let (kinds, data) = (kinds.collect::<Vec<_>>(), data.collect::<Dictionary>());
            xpc!({ "types": XPCObject::Array(kinds), "data": XPCObject::Dictionary(data) })
        });
        let message = xpc!({
            "command": "SET",
            "pasteboardName": GENERAL_PASTEBOARD,
            "items": XPCObject::Array(items.collect()),
            "sourceMetadata": XPCObject::Null,
        });
        self.0.send_object(message, true).await?;
        self.0.recv().await?;
        Ok(())
    }
}
