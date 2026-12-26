//! Mac clipboard access and change polling: text, rich text (HTML) and images.

use std::sync::Mutex;
use std::time::Duration;

use objc2::AllocAnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSPasteboard, NSPasteboardTypeHTML, NSPasteboardTypePNG,
    NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSData, NSDictionary, NSString};
use tokio::sync::broadcast;

use crate::clip::{self, Clip};
use crate::control::ServerMsg;

const POLL: Duration = Duration::from_millis(300);

/// Everything Glass does with the pasteboard goes through here, one thread at a time: AppKit
/// shares one `NSPasteboard`, whose cache of types isn't thread-safe (reading refreshes it
/// too), so two threads at once crash. An Objective-C exception gives `None`, not an abort.
fn with<T>(f: impl FnOnce(&NSPasteboard) -> T) -> Option<T> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // The threads that come here have no pool of their own.
    autoreleasepool(|_| {
        objc2::exception::catch(std::panic::AssertUnwindSafe(|| f(&board())))
            .inspect_err(|e| tracing::warn!("clipboard: {e:?}"))
            .ok()
    })
}

#[cfg(not(test))]
fn board() -> objc2::rc::Retained<NSPasteboard> {
    NSPasteboard::generalPasteboard()
}

/// Tests leave the clipboard of whoever runs them alone.
#[cfg(test)]
fn board() -> objc2::rc::Retained<NSPasteboard> {
    NSPasteboard::pasteboardWithName(&NSString::from_str(&format!("dev.glassdesk.test.{}", std::process::id())))
}

/// Changes each time something is copied on this Mac.
pub fn change_count() -> isize {
    with(|pb| pb.changeCount()).unwrap_or_default()
}

pub fn set_text(text: &str) {
    with(|pb| {
        pb.clearContents();
        pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    });
}

/// Text, HTML and an image at once. The image goes on as PNG and TIFF (older apps only
/// read TIFF), whatever format it came in.
pub fn set(c: &Clip) {
    autoreleasepool(|_| {
        // Converted first: a big image takes a while, and others wait for the pasteboard.
        let (png, tiff) = c.image.as_deref().map_or((None, None), |bytes| {
            let data = NSData::with_bytes(bytes);
            let tiff = NSImage::initWithData(NSImage::alloc(), &data).and_then(|i| i.TIFFRepresentation());
            let png = if clip::is_png(bytes) { Some(data) } else { tiff.as_deref().and_then(png_from) };
            (png, tiff)
        });
        with(|pb| {
            pb.clearContents();
            if !c.text.is_empty() {
                pb.setString_forType(&NSString::from_str(&c.text), unsafe { NSPasteboardTypeString });
            }
            if let Some(html) = &c.html {
                pb.setString_forType(&NSString::from_str(html), unsafe { NSPasteboardTypeHTML });
            }
            if let Some(png) = &png {
                pb.setData_forType(Some(png), unsafe { NSPasteboardTypePNG });
            }
            if let Some(tiff) = &tiff {
                pb.setData_forType(Some(tiff), unsafe { NSPasteboardTypeTIFF });
            }
        });
    });
}

/// Files, as Finder copies them: pasting in a Finder window copies them there.
pub fn set_files(paths: &[std::path::PathBuf]) -> bool {
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::NSPasteboardWriting;
    use objc2_foundation::{NSArray, NSURL};
    let urls: Vec<_> = paths
        .iter()
        .map(|p| ProtocolObject::<dyn NSPasteboardWriting>::from_retained(NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()))))
        .collect();
    with(|pb| {
        pb.clearContents();
        pb.writeObjects(&NSArray::from_retained_slice(&urls))
    })
    .unwrap_or(false)
}

/// The files on the clipboard, as Finder copies them (one file URL per item).
pub fn files() -> Vec<std::path::PathBuf> {
    with(|pb| {
        let Some(items) = pb.pasteboardItems() else { return Vec::new() };
        items
            .iter()
            .filter_map(|item| item.stringForType(unsafe { objc2_app_kit::NSPasteboardTypeFileURL }))
            .filter_map(|url| objc2_foundation::NSURL::URLWithString(&url))
            .filter(|url| url.isFileURL())
            .filter_map(|url| url.path().map(|p| std::path::PathBuf::from(p.to_string())))
            .collect()
    })
    .unwrap_or_default()
}

fn png_from(data: &NSData) -> Option<objc2::rc::Retained<NSData>> {
    let rep = NSBitmapImageRep::imageRepWithData(data)?;
    unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }
}

/// The clipboard's image as PNG (converted from TIFF when that's all there is).
pub fn image_png() -> Option<Vec<u8>> {
    let png = with(|pb| pb.dataForType(unsafe { NSPasteboardTypePNG }).map(|d| d.to_vec())).flatten();
    png.or_else(|| {
        let tiff = with(|pb| pb.dataForType(unsafe { NSPasteboardTypeTIFF })).flatten()?;
        autoreleasepool(|_| png_from(&tiff).map(|d| d.to_vec()))
    })
}

/// The clipboard's text, HTML, and whether there's an image.
pub fn read() -> (String, Option<String>, bool) {
    with(|pb| {
        let text = pb.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string()).unwrap_or_default();
        let html = pb.stringForType(unsafe { NSPasteboardTypeHTML }).map(|s| s.to_string());
        let types = pb.types().map(|t| t.iter().map(|t| t.to_string()).collect::<Vec<_>>()).unwrap_or_default();
        let image = [unsafe { NSPasteboardTypePNG }, unsafe { NSPasteboardTypeTIFF }]
            .iter()
            .any(|t| types.iter().any(|x| *x == t.to_string()));
        (text, html, image)
    })
    .unwrap_or_default()
}

/// What a viewer hears about a change: text, rich text, and whether there's an image.
fn snapshot() -> ServerMsg {
    let (text, html, image) = read();
    ServerMsg::Clipboard { text, html: clip::html_for_viewer(html), image }
}

/// Broadcasts the clipboard whenever it changes on the Mac.
pub fn watch(events: broadcast::Sender<ServerMsg>) {
    std::thread::spawn(move || {
        let mut last = change_count();
        loop {
            std::thread::sleep(POLL);
            let count = change_count();
            if count == last {
                continue;
            }
            last = count;
            if let msg @ ServerMsg::Clipboard { .. } = snapshot()
                && matches!(&msg, ServerMsg::Clipboard { text, html, image } if !text.is_empty() || html.is_some() || *image)
            {
                let _ = events.send(msg);
            }
        }
    });
}

/// The real system clipboard.
pub struct SystemClipboard;

impl crate::media::Clipboard for SystemClipboard {
    fn set_text(&self, text: &str) {
        set_text(text)
    }

    fn set(&self, c: &Clip) {
        set(c)
    }

    fn image_png(&self) -> Option<Vec<u8>> {
        image_png()
    }

    fn set_files(&self, paths: &[std::path::PathBuf]) -> bool {
        set_files(paths)
    }

    fn files(&self) -> Vec<std::path::PathBuf> {
        files()
    }

    fn change_count(&self) -> u64 {
        change_count() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two watchers and a viewer's paste, at once, crashed the host (#354).
    #[test]
    fn threads_share_the_pasteboard() {
        let until = std::time::Instant::now() + Duration::from_secs(3);
        let busy = || std::time::Instant::now() < until;
        let file = std::env::temp_dir();
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| while busy() { snapshot(); });
                s.spawn(|| while busy() { files(); });
            }
            s.spawn(|| {
                while busy() {
                    set(&Clip { text: "text".into(), html: Some("<b>text</b>".into()), image: None });
                    set_files(std::slice::from_ref(&file));
                }
            });
        });
        set_text("last");
        assert_eq!(read(), ("last".into(), None, false));
        assert!(set_files(std::slice::from_ref(&file)));
        assert_eq!(files().len(), 1);
        with(|pb| pb.clearContents());
    }

    #[test]
    fn an_exception_is_not_the_end() {
        let raised = with(|_| objc2_foundation::NSArray::<NSString>::new().objectAtIndex(5));
        assert!(raised.is_none());
        assert!(with(|_| ()).is_some());
    }
}
