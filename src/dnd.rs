//! Dragging things into the window on macOS: Finder files and folders, web links,
//! and promised files (an e-mail dragged out of Outlook arrives as a promised `.eml`).
//!
//! winit only understands plain file names, so its window delegate gets our own
//! drag methods. The rule that matters for Outlook: ask for the promised file first
//! and never read the promise entries of the pasteboard before that, or macOS
//! cancels the promise (error 3072). Outlook is sandboxed and can't write to the
//! temp folder, so promised files go to a hidden folder in Downloads.

#[derive(Clone, Debug)]
pub enum DropItem {
    /// A file or folder from the Finder (its real path).
    Path(std::path::PathBuf),
    /// A web address with its title, if the source gave one.
    Url { url: String, title: String },
    /// A promised file (e.g. an Outlook mail as .eml) that has now been written.
    Promised(std::path::PathBuf),
    /// Something went wrong; the text says what.
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct DropEvent {
    /// Where it was dropped, in window points from the top left.
    pub pos: (f32, f32),
    pub items: Vec<DropItem>,
    /// Promised files still on their way (they arrive as later events).
    pub pending: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverKind {
    Files,
    Link,
    Mail,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Hover {
    pub pos: (f32, f32),
    pub kind: HoverKind,
}

/// Folder where promised files are written (one subfolder per drop).
pub fn drop_root() -> std::path::PathBuf {
    match dirs::download_dir() {
        Some(d) if d.is_dir() => d.join(".Circle-ToDo-Ablage"),
        _ => std::env::temp_dir().join("Circle-ToDo-Ablage"),
    }
}

/// Text that came with a drop of promised files (e.g. the date of a dragged appointment),
/// by the folder the files are written to.
static HINTS: std::sync::Mutex<Vec<(std::path::PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

/// The text that came with the drop that wrote `file`, if any.
pub fn hint_for(file: &std::path::Path) -> Option<String> {
    let dir = file.parent()?;
    HINTS.lock().ok()?.iter().find(|(d, _)| d == dir).map(|(_, t)| t.clone())
}

#[allow(dead_code)]
fn set_hint(dir: std::path::PathBuf, text: String) {
    if let Ok(mut h) = HINTS.lock() {
        h.retain(|(d, _)| d.exists());
        h.push((dir, text));
    }
}

/// Writes an appointment as an .ics file into the app's folder in Downloads
/// (sandboxed apps like Outlook may read it there) and returns its path.
pub fn write_ics_file(title: &str, ics: &str) -> Result<std::path::PathBuf, String> {
    let dir = drop_root().join("raus");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' })
        .take(60)
        .collect();
    let file = dir.join(format!("{}.ics", if safe.trim().is_empty() { "Termin" } else { safe.trim() }));
    std::fs::write(&file, ics).map_err(|e| e.to_string())?;
    Ok(file)
}

/// Opens an .ics file in Outlook (or, without Outlook, in the calendar app the system uses).
pub fn open_in_calendar(file: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let outlook = std::process::Command::new("open").args(["-b", "com.microsoft.Outlook"]).arg(file).status();
        if matches!(outlook, Ok(s) if s.success()) {
            log(&format!("Termin in Outlook geöffnet: {}", file.display()));
            return Ok(());
        }
        let any = std::process::Command::new("open").arg(file).status().map_err(|e| e.to_string())?;
        if any.success() {
            log(&format!("Termin im Kalender geöffnet: {}", file.display()));
            return Ok(());
        }
        Err("no calendar app".into())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = file;
        Err("only on macOS".into())
    }
}

/// Short log of every drop (type names and steps only, never content).
pub fn log(line: &str) {
    let Some(dir) = dirs::home_dir().map(|h| h.join("Library/Logs/Circle-ToDo")) else { return };
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("ablegen.log");
    if std::fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("ablegen.old.log"));
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} {line}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;
    pub fn install(_ctx: &egui::Context) -> bool {
        true
    }
    pub fn inject(_ev: DropEvent) {}
    pub fn drag_out(_title: &str, _ics: &str, _text: &str, _pos: (f32, f32)) -> Result<(), String> {
        Err("only on macOS".into())
    }
    pub fn take_drag_out_end() -> Option<(usize, bool)> {
        None
    }
    pub fn take() -> Vec<DropEvent> {
        Vec::new()
    }
    pub fn hover() -> Option<Hover> {
        None
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use std::cell::RefCell;
    use std::ffi::CStr;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{class, define_class, msg_send, sel, MainThreadOnly};
    use objc2_foundation::{NSArray, NSCopying, NSError, NSPoint, NSRect, NSString, NSURL};

    static QUEUE: Mutex<Vec<DropEvent>> = Mutex::new(Vec::new());
    static HOVER: Mutex<Option<Hover>> = Mutex::new(None);
    static CTX: OnceLock<egui::Context> = OnceLock::new();
    static INSTALLED: Mutex<bool> = Mutex::new(false);
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    thread_local! {
        /// Promise receivers must stay alive until the file has been written.
        static KEEP: RefCell<Vec<Retained<AnyObject>>> = const { RefCell::new(Vec::new()) };
        static OPQUEUE: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    }

    /// Types never to read before the promised file has been asked for.
    const PROMISE_TYPES: [&str; 5] = [
        "com.apple.pasteboard.promised-file-url",
        "com.apple.NSFilePromiseItemMetaData",
        "com.apple.pasteboard.NSFilePromiseID",
        "Apple files promise pasteboard type",
        "NSPromiseContentsPboardType",
    ];

    const ACCEPTED: [&str; 18] = [
        "public.file-url",
        "NSFilenamesPboardType",
        "public.url",
        "NSURLPboardType",
        "public.url-name",
        "public.utf8-plain-text",
        "NSStringPboardType",
        "public.html",
        "com.apple.ical.ics",
        "com.apple.pasteboard.promised-file-url",
        "com.apple.NSFilePromiseItemMetaData",
        "com.apple.pasteboard.NSFilePromiseID",
        "Apple files promise pasteboard type",
        "NSPromiseContentsPboardType",
        "com.apple.pasteboard.promised-suggested-file-name",
        "com.microsoft.kOlxMessagePasteboardType",
        "WMOutlookInternalFilePromisePboardType",
        "com.microsoft.olxcalendareventpasteboardtype",
    ];

    fn repaint() {
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
    }

    /// Picture checks: pretend something was dropped.
    pub fn inject(ev: DropEvent) {
        push(ev);
    }

    fn push(ev: DropEvent) {
        if let Ok(mut q) = QUEUE.lock() {
            q.push(ev);
        }
        repaint();
    }

    pub fn take() -> Vec<DropEvent> {
        QUEUE.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    pub fn hover() -> Option<Hover> {
        HOVER.lock().ok().and_then(|h| *h)
    }

    fn set_hover(h: Option<Hover>) {
        if let Ok(mut g) = HOVER.lock() {
            *g = h;
        }
        repaint();
    }

    unsafe fn replace(cls: &AnyClass, sel: Sel, imp: Imp, types: &CStr) {
        objc2::ffi::class_replaceMethod(cls as *const AnyClass as *mut AnyClass, sel, imp, types.as_ptr());
    }

    /// Hooks the window's drag handling. Returns false while the window doesn't exist yet.
    pub fn install(ctx: &egui::Context) -> bool {
        let _ = CTX.set(ctx.clone());
        let Some(mtm) = objc2::MainThreadMarker::new() else { return false };
        let Some(cls) = AnyClass::get(c"WinitWindowDelegate") else {
            if std::env::var("CIRCLE_TODO_DND_TEST").is_ok() {
                eprintln!("dnd: no WinitWindowDelegate class");
            }
            return false;
        };
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let windows = app.windows();
        if windows.count() == 0 {
            return false;
        }
        {
            let mut done = INSTALLED.lock().unwrap();
            if !*done {
                unsafe {
                    type F1 = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize;
                    type F2 = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool;
                    type F3 = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject);
                    let entered: Imp = std::mem::transmute::<F1, Imp>(dragging_entered);
                    let updated: Imp = std::mem::transmute::<F1, Imp>(dragging_entered);
                    let prepare: Imp = std::mem::transmute::<F2, Imp>(prepare_drag);
                    let perform: Imp = std::mem::transmute::<F2, Imp>(perform_drag);
                    let exited: Imp = std::mem::transmute::<F3, Imp>(dragging_exited);
                    replace(cls, sel!(draggingEntered:), entered, c"Q@:@");
                    replace(cls, sel!(draggingUpdated:), updated, c"Q@:@");
                    replace(cls, sel!(prepareForDragOperation:), prepare, c"B@:@");
                    replace(cls, sel!(performDragOperation:), perform, c"B@:@");
                    replace(cls, sel!(draggingExited:), exited, c"v@:@");
                }
                *done = true;
            }
        }
        // Accept every type we understand (plus what the promise receiver reads).
        let mut names: Vec<Retained<NSString>> = ACCEPTED.iter().map(|s| NSString::from_str(s)).collect();
        unsafe {
            if let Some(rc) = AnyClass::get(c"NSFilePromiseReceiver") {
                let extra: Option<Retained<NSArray<NSString>>> = msg_send![rc, readableDraggedTypes];
                if let Some(extra) = extra {
                    for t in extra.iter() {
                        names.push(t.copy());
                    }
                }
            }
        }
        let types = NSArray::from_retained_slice(&names);
        for w in windows.iter() {
            unsafe {
                let del: Option<Retained<AnyObject>> = msg_send![&*w, delegate];
                if del.map(|d| d.class().name() == c"WinitWindowDelegate").unwrap_or(false) {
                    let _: () = msg_send![&*w, registerForDraggedTypes: &*types];
                }
            }
        }
        log("Ablegen bereit");
        if std::env::var("CIRCLE_TODO_DND_TEST").is_ok() {
            eprintln!("dnd: installed, {} window(s), {} types", windows.count(), types.count());
        }
        true
    }

    unsafe fn pasteboard(info: &AnyObject) -> Option<Retained<AnyObject>> {
        msg_send![info, draggingPasteboard]
    }

    /// Type names only: reading these never touches the data.
    unsafe fn type_names(pb: &AnyObject) -> Vec<String> {
        let types: Option<Retained<NSArray<NSString>>> = msg_send![pb, types];
        types.map(|a| a.iter().map(|s| s.to_string()).collect()).unwrap_or_default()
    }

    /// Drop position in window points, measured from the top left.
    unsafe fn location(info: &AnyObject) -> (f32, f32) {
        let p: NSPoint = msg_send![info, draggingLocation];
        let win: Option<Retained<AnyObject>> = msg_send![info, draggingDestinationWindow];
        let Some(win) = win else { return (p.x as f32, p.y as f32) };
        let view: Option<Retained<AnyObject>> = msg_send![&*win, contentView];
        let Some(view) = view else { return (p.x as f32, p.y as f32) };
        let lp: NSPoint = msg_send![&*view, convertPoint: p, fromView: None::<&AnyObject>];
        let frame: NSRect = msg_send![&*view, frame];
        let flipped: Bool = msg_send![&*view, isFlipped];
        let y = if flipped.as_bool() { lp.y } else { frame.size.height - lp.y };
        (lp.x as f32, y as f32)
    }

    fn is_outlook(types: &[String]) -> bool {
        types.iter().any(|t| t.contains("Olx") || t.contains("com.microsoft") || t.contains("promised-suggested-file-name"))
    }

    /// Real file promises only. Browsers also put `dyn.` types on a link drag, so those
    /// don't count (they must not be read before a promise is asked for, that's all).
    fn has_promise(types: &[String]) -> bool {
        types.iter().any(|t| PROMISE_TYPES.contains(&t.as_str()))
    }

    /// A web link: a browser drag (public.url and friends).
    fn has_web_url(types: &[String]) -> bool {
        types.iter().any(|t| {
            t == "public.url" || t == "NSURLPboardType" || t == "Apple URL pasteboard type" || t == "WebURLsWithTitlesPboardType"
        })
    }

    fn has_file_url(types: &[String]) -> bool {
        types.iter().any(|t| t == "public.file-url" || t == "NSFilenamesPboardType")
    }

    fn classify(types: &[String]) -> HoverKind {
        if is_outlook(types) {
            if types.iter().any(|t| t.to_ascii_lowercase().contains("calendarevent") || t == "com.apple.ical.ics") {
                HoverKind::Other
            } else {
                HoverKind::Mail
            }
        } else if has_web_url(types) && !has_file_url(types) {
            HoverKind::Link
        } else if has_file_url(types) || has_promise(types) {
            HoverKind::Files
        } else if types.iter().any(|t| t == "public.url" || t == "NSURLPboardType" || t.contains("plain-text")) {
            HoverKind::Link
        } else {
            HoverKind::Other
        }
    }

    /// A drag that started in this app (a task dragged out): our window doesn't take it.
    unsafe fn from_us(info: &AnyObject) -> bool {
        let src: Option<Retained<AnyObject>> = msg_send![info, draggingSource];
        src.is_some()
    }

    extern "C-unwind" fn dragging_entered(_this: *mut AnyObject, _cmd: Sel, info: *mut AnyObject) -> usize {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            let info = info.as_ref()?;
            if from_us(info) {
                set_hover(None);
                return None;
            }
            let pb = pasteboard(info)?;
            let kind = classify(&type_names(&pb));
            set_hover(Some(Hover { pos: location(info), kind }));
            Some(())
        }));
        // NSDragOperationCopy
        if matches!(r, Ok(Some(()))) { 1 } else { 0 }
    }

    extern "C-unwind" fn dragging_exited(_this: *mut AnyObject, _cmd: Sel, _info: *mut AnyObject) {
        set_hover(None);
    }

    extern "C-unwind" fn prepare_drag(_this: *mut AnyObject, _cmd: Sel, _info: *mut AnyObject) -> Bool {
        Bool::YES
    }

    extern "C-unwind" fn perform_drag(_this: *mut AnyObject, _cmd: Sel, info: *mut AnyObject) -> Bool {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { perform(&*info) }));
        set_hover(None);
        match r {
            Ok(ok) => Bool::new(ok),
            Err(_) => {
                log("Fehler: Absturz beim Ablegen abgefangen");
                Bool::NO
            }
        }
    }

    unsafe fn perform(info: &AnyObject) -> bool {
        if from_us(info) {
            return false;
        }
        let pos = location(info);
        let Some(pb) = pasteboard(info) else { return false };
        let types = type_names(&pb);
        log(&format!("Abgelegt, Typen: {}", types.join(", ")));
        let outlook = is_outlook(&types);
        if outlook || (has_promise(&types) && !has_file_url(&types) && !has_web_url(&types)) {
            let (pending, dest) = receive_promises(info, &pb, pos);
            // Only now (the files are asked for) the rest may be read: for an appointment
            // the plain text can name the date of the dragged occurrence.
            if pending > 0 && types.iter().any(|t| t.to_ascii_lowercase().contains("calendarevent") || t == "com.apple.ical.ics") {
                let t = NSString::from_str("public.utf8-plain-text");
                let text: Option<Retained<NSString>> = msg_send![&*pb, stringForType: &*t];
                if let Some(text) = text.map(|s| s.to_string()).filter(|s| !s.trim().is_empty()) {
                    log(&format!("Termin-Text mitgeliefert ({} Zeichen)", text.chars().count()));
                    set_hint(dest, text);
                }
            }
            if pending == 0 {
                // No file came: a link or file may still be on the pasteboard.
                let items = read_items(&pb);
                if !items.is_empty() {
                    log(&format!("{} Eintrag/Einträge gelesen (statt Datei-Versprechen)", items.len()));
                    push(DropEvent { pos, items, pending: 0 });
                    return true;
                }
                let msg = if outlook {
                    crate::i18n::t(
                        "Outlook hat keine Datei geliefert. Zieh die Mail zuerst auf den Schreibtisch und dann die .eml-Datei auf den Kreis.",
                        "Outlook delivered no file. Drag the mail to the Desktop first, then drag the .eml file onto the circle.",
                    )
                } else {
                    crate::i18n::t("Es kam keine Datei an.", "No file arrived.")
                };
                push(DropEvent { pos, items: vec![DropItem::Failed(msg.to_string())], pending: 0 });
            } else {
                push(DropEvent { pos, items: Vec::new(), pending });
            }
            return true;
        }
        let items = read_items(&pb);
        log(&format!("{} Eintrag/Einträge gelesen", items.len()));
        if items.is_empty() {
            return false;
        }
        push(DropEvent { pos, items, pending: 0 });
        true
    }

    // ---------- dragging a task out of the app (e.g. into the Outlook calendar) ----------

    /// How the last drag out ended (the drop operation; 0 = nobody took it), once.
    static DRAG_OUT_END: Mutex<Option<(usize, bool)>> = Mutex::new(None);
    /// The app window's frame on the screen when the drag started (x, y, width, height).
    static WINDOW_FRAME: Mutex<Option<(f64, f64, f64, f64)>> = Mutex::new(None);

    /// How the last drag out ended: the target's drop operation (0 = nobody took it) and
    /// whether it was let go outside the app's window. Given once.
    pub fn take_drag_out_end() -> Option<(usize, bool)> {
        DRAG_OUT_END.lock().ok().and_then(|mut g| g.take())
    }

    define_class!(
        #[unsafe(super(objc2::runtime::NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "CircleToDoDragSource"]
        struct DragSource;

        impl DragSource {
            #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
            fn op_mask(&self, _session: *mut AnyObject, _context: isize) -> usize {
                // Copy | Link | Generic: whatever the target likes.
                // Every operation (copy, link, move, ...): whatever the target wants.
                usize::MAX
            }

            #[unsafe(method(draggingSession:endedAtPoint:operation:))]
            fn ended(&self, _session: *mut AnyObject, point: NSPoint, operation: usize) {
                let outside = WINDOW_FRAME
                    .lock()
                    .ok()
                    .and_then(|f| *f)
                    .map(|(x, y, w, h)| point.x < x || point.x > x + w || point.y < y || point.y > y + h)
                    .unwrap_or(true);
                log(&format!(
                    "Herausziehen beendet, Ziel-Operation {operation}, {}",
                    if outside { "außerhalb des Fensters" } else { "im Fenster" }
                ));
                if let Ok(mut g) = DRAG_OUT_END.lock() {
                    *g = Some((operation, outside));
                }
                repaint();
            }
        }
    );

    thread_local! {
        static SOURCE: RefCell<Option<Retained<DragSource>>> = const { RefCell::new(None) };
    }

    /// Starts a system drag of a task: an appointment as calendar data and as an .ics file,
    /// plus the text. `pos` is the pointer in window points from the top left.
    pub fn drag_out(title: &str, ics: &str, text: &str, pos: (f32, f32)) -> Result<(), String> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { drag_out_inner(title, ics, text, pos) })) {
            Ok(r) => r,
            Err(_) => {
                log("Fehler: Absturz beim Herausziehen abgefangen");
                Err("internal error".into())
            }
        }
    }

    unsafe fn drag_out_inner(title: &str, ics: &str, text: &str, pos: (f32, f32)) -> Result<(), String> {
        let mtm = objc2::MainThreadMarker::new().ok_or("not on the main thread")?;
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let mut window = None;
        for w in app.windows().iter() {
            let del: Option<Retained<AnyObject>> = msg_send![&*w, delegate];
            if del.map(|d| d.class().name() == c"WinitWindowDelegate").unwrap_or(false) {
                window = Some(w);
                break;
            }
        }
        let window = window.ok_or("no window")?;
        let wf: NSRect = msg_send![&*window, frame];
        if let Ok(mut g) = WINDOW_FRAME.lock() {
            *g = Some((wf.origin.x, wf.origin.y, wf.size.width, wf.size.height));
        }
        let view: Option<Retained<AnyObject>> = msg_send![&*window, contentView];
        let view = view.ok_or("no view")?;

        let _ = text;
        let file = write_ics_file(title, ics)?;
        // Like a calendar file dragged from the Finder: the file's URL is the whole drag.
        let path = NSString::from_str(&file.to_string_lossy());
        let item: Retained<NSURL> = msg_send![class!(NSURL), fileURLWithPath: &*path];

        let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class!(NSDraggingItem), alloc];
        let ditem: Retained<AnyObject> = msg_send![alloc, initWithPasteboardWriter: &*item];
        let frame: NSRect = msg_send![&*view, frame];
        let flipped: Bool = msg_send![&*view, isFlipped];
        let (x, y) = (pos.0 as f64, pos.1 as f64);
        let vy = if flipped.as_bool() { y } else { frame.size.height - y };
        let img: Option<Retained<AnyObject>> = msg_send![&*app, applicationIconImage];
        let rect = NSRect::new(NSPoint::new(x - 24.0, vy - 24.0), objc2_foundation::NSSize::new(48.0, 48.0));
        let _: () = msg_send![&*ditem, setDraggingFrame: rect, contents: img.as_deref()];

        // A mouse-drag event at the pointer, in window coordinates.
        let wn: isize = msg_send![&*window, windowNumber];
        let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
        let ts: f64 = msg_send![&*info, systemUptime];
        let loc = NSPoint::new(x, frame.size.height - y);
        let ev: Option<Retained<AnyObject>> = msg_send![
            class!(NSEvent),
            mouseEventWithType: 6usize,
            location: loc,
            modifierFlags: 0usize,
            timestamp: ts,
            windowNumber: wn,
            context: None::<&AnyObject>,
            eventNumber: 0isize,
            clickCount: 1isize,
            pressure: 1.0f32
        ];
        let ev = ev.ok_or("no event")?;

        let source = SOURCE.with(|s| {
            s.borrow_mut()
                .get_or_insert_with(|| {
                    let a = DragSource::alloc(mtm);
                    msg_send![a, init]
                })
                .clone()
        });
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*ditem];
        // Tests: everything is prepared, but no real drag grabs the mouse.
        if std::env::var("CIRCLE_TODO_DRAGOUT_DRY").is_ok() {
            log(&format!("Herausziehen vorbereitet (Probelauf): {}", file.display()));
            return Ok(());
        }
        let session: Option<Retained<AnyObject>> =
            msg_send![&*view, beginDraggingSessionWithItems: &*items, event: &*ev, source: &*source];
        if session.is_none() {
            return Err("no drag session".into());
        }
        log(&format!("Herausziehen gestartet: {}", file.display()));
        Ok(())
    }

    fn new_drop_folder() -> PathBuf {
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ms = chrono::Local::now().timestamp_millis();
        let dir = drop_root().join(format!("drop-{ms}-{n}"));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn op_queue() -> Retained<AnyObject> {
        OPQUEUE.with(|q| {
            q.borrow_mut()
                .get_or_insert_with(|| unsafe { msg_send![class!(NSOperationQueue), new] })
                .clone()
        })
    }

    /// Ask for the promised files first; returns how many were promised.
    unsafe fn receive_promises(info: &AnyObject, pb: &AnyObject, pos: (f32, f32)) -> (usize, PathBuf) {
        let dest = new_drop_folder();
        let dest_str = NSString::from_str(&dest.to_string_lossy());
        let dest_url: Retained<NSURL> = msg_send![class!(NSURL), fileURLWithPath: &*dest_str, isDirectory: Bool::YES];
        let mut count = 0;
        if let Some(rc) = AnyClass::get(c"NSFilePromiseReceiver") {
            let rc_obj = &*(rc as *const AnyClass as *const AnyObject);
            let classes: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: rc_obj];
            let options: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
            let receivers: Option<Retained<NSArray<AnyObject>>> =
                msg_send![pb, readObjectsForClasses: &*classes, options: &*options];
            let receivers: Vec<Retained<AnyObject>> = receivers.map(|a| a.iter().collect()).unwrap_or_default();
            log(&format!("Neueres Verfahren: {} Datei-Versprechen", receivers.len()));
            let queue = op_queue();
            for r in receivers {
                KEEP.with(|k| k.borrow_mut().push(r.clone()));
                let reader = RcBlock::new(move |url: *mut NSURL, err: *mut NSError| {
                    let item = if let Some(err) = err.as_ref() {
                        let code = err.code();
                        let text = err.localizedDescription().to_string();
                        log(&format!("Fehler beim Empfangen: {text} (Code {code})"));
                        DropItem::Failed(format!("{text} (Code {code})"))
                    } else if let Some(path) = url.as_ref().and_then(|u| u.path()) {
                        let p = PathBuf::from(path.to_string());
                        log(&format!("Datei erhalten: {}", p.display()));
                        DropItem::Promised(p)
                    } else {
                        DropItem::Failed("no file".into())
                    };
                    push(DropEvent { pos, items: vec![item], pending: 0 });
                });
                let _: () = msg_send![
                    &*r,
                    receivePromisedFilesAtDestination: &*dest_url,
                    options: &*options,
                    operationQueue: &*queue,
                    reader: &*reader
                ];
                count += 1;
            }
        }
        if count == 0 {
            // Older way: name a folder, then wait for the files to appear there.
            let names: Option<Retained<NSArray<NSString>>> =
                msg_send![info, namesOfPromisedFilesDroppedAtDestination: &*dest_url];
            let n = names.map(|a| a.count()).unwrap_or(0);
            log(&format!("Älteres Verfahren: {n} Datei(en) angekündigt"));
            if n > 0 {
                watch_folder(dest.clone(), n, pos);
                count = n;
            }
        }
        (count, dest)
    }

    /// Reports files in `dir` once their size is above 0 and stops changing (90 s at most).
    fn watch_folder(dir: PathBuf, expected: usize, pos: (f32, f32)) {
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let mut sizes: std::collections::HashMap<PathBuf, u64> = Default::default();
            let mut done: Vec<PathBuf> = Vec::new();
            while start.elapsed().as_secs() < 90 && done.len() < expected {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    if done.contains(&p) || p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(true) {
                        continue;
                    }
                    let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                    if len > 0 && sizes.get(&p) == Some(&len) {
                        log(&format!("Datei erhalten: {}", p.display()));
                        push(DropEvent { pos, items: vec![DropItem::Promised(p.clone())], pending: 0 });
                        done.push(p.clone());
                    }
                    sizes.insert(p, len);
                }
            }
            if done.len() < expected {
                log("Zeitüberschreitung beim Warten auf die Datei");
                push(DropEvent {
                    pos,
                    items: vec![DropItem::Failed(crate::i18n::t("Die Datei kam nicht an (90 s gewartet).", "The file never arrived (waited 90 s).").to_string())],
                    pending: 0,
                });
            }
        });
    }

    unsafe fn item_string(item: &AnyObject, ty: &str) -> Option<String> {
        let t = NSString::from_str(ty);
        let s: Option<Retained<NSString>> = msg_send![item, stringForType: &*t];
        s.map(|s| s.to_string()).filter(|s| !s.trim().is_empty())
    }

    /// Finder files/folders and web links (no promises here).
    unsafe fn read_items(pb: &AnyObject) -> Vec<DropItem> {
        let mut out = Vec::new();
        let items: Option<Retained<NSArray<AnyObject>>> = msg_send![pb, pasteboardItems];
        for item in items.map(|a| a.iter().collect::<Vec<_>>()).unwrap_or_default() {
            if let Some(s) = item_string(&item, "public.file-url") {
                // Finder may give file reference URLs (file:///.file/id=...): resolve them.
                let ns = NSString::from_str(&s);
                let url: Option<Retained<NSURL>> = msg_send![class!(NSURL), URLWithString: &*ns];
                let path = url
                    .and_then(|u| {
                        let real: Option<Retained<NSURL>> = msg_send![&*u, filePathURL];
                        real
                    })
                    .and_then(|u| u.path())
                    .map(|p| PathBuf::from(p.to_string()));
                if let Some(p) = path {
                    out.push(DropItem::Path(p));
                    continue;
                }
            }
            if let Some(u) = item_string(&item, "public.url") {
                if u.starts_with("file://") {
                    if let Some(p) = file_url_to_path(&u) {
                        out.push(DropItem::Path(p));
                        continue;
                    }
                }
                let title = item_string(&item, "public.url-name").unwrap_or_default();
                out.push(DropItem::Url { url: u.trim().to_string(), title });
                continue;
            }
            if let Some(text) = item_string(&item, "public.utf8-plain-text") {
                let t = text.trim();
                if (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace) {
                    out.push(DropItem::Url { url: t.to_string(), title: String::new() });
                }
            }
        }
        if out.is_empty() {
            // Older apps: a list of file names.
            let t = NSString::from_str("NSFilenamesPboardType");
            let list: Option<Retained<AnyObject>> = msg_send![pb, propertyListForType: &*t];
            if let Some(list) = list {
                let is_array: Bool = msg_send![&*list, isKindOfClass: class!(NSArray)];
                if is_array.as_bool() {
                    let arr: Retained<NSArray<NSString>> = Retained::cast_unchecked(list);
                    for s in arr.iter() {
                        out.push(DropItem::Path(PathBuf::from(s.to_string())));
                    }
                }
            }
        }
        out
    }

    #[cfg(test)]
    pub fn routes_to_promise_for_test(types: &[&str]) -> bool {
        let t: Vec<String> = types.iter().map(|s| s.to_string()).collect();
        is_outlook(&t) || (has_promise(&t) && !has_file_url(&t) && !has_web_url(&t))
    }

    #[cfg(test)]
    pub unsafe fn read_items_for_test(pb: &AnyObject) -> Vec<DropItem> {
        read_items(pb)
    }

    fn file_url_to_path(u: &str) -> Option<PathBuf> {
        let rest = u.strip_prefix("file://")?;
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let bytes = rest.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let Ok(v) = u8::from_str_radix(&rest[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        Some(PathBuf::from(String::from_utf8_lossy(&out).into_owned()))
    }
}

pub use imp::{drag_out, hover, inject, install, take, take_drag_out_end};

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    unsafe fn add_item(pb: &AnyObject, pairs: &[(&str, &str)]) {
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        for (ty, val) in pairs {
            let v = NSString::from_str(val);
            let t = NSString::from_str(ty);
            let _: Bool = msg_send![&*item, setString: &*v, forType: &*t];
        }
        let arr: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: Bool = msg_send![pb, writeObjects: &*arr];
    }

    #[test]
    fn chrome_link_is_not_a_promise() {
        // Types logged for a link dragged out of Chrome.
        let chrome = [
            "public.url-name",
            "CorePasteboardFlavorType 0x75726C6E",
            "public.utf8-plain-text",
            "NSStringPboardType",
            "public.url",
            "CorePasteboardFlavorType 0x75726C20",
            "dyn.ah62d4rv4gu8yc6durvwwaznwmuuha2pxsvw0e55bsmwca7d3sbwu",
            "Apple URL pasteboard type",
            "dyn.ah62d4rv4gu8zs3pcnzme2641rf4guzdmsv0gn64uqm10c6xenv61a3k",
            "WebURLsWithTitlesPboardType",
            "org.chromium.chromium-initiated-drag",
        ];
        assert!(!imp::routes_to_promise_for_test(&chrome));
        // An Outlook mail still goes the promise way.
        assert!(imp::routes_to_promise_for_test(&["com.apple.NSFilePromiseItemMetaData", "com.microsoft.kOlxMessagePasteboardType"]));
    }

    #[test]
    fn reads_files_and_links() {
        let dir = std::env::temp_dir().join("circle-todo-dnd-test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("Notiz mit Leerzeichen.txt");
        std::fs::write(&file, "x").unwrap();
        unsafe {
            let pb: Retained<AnyObject> = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let _: isize = msg_send![&*pb, clearContents];
            let url = format!("file://{}", file.display().to_string().replace(' ', "%20"));
            add_item(&pb, &[("public.file-url", &url)]);
            add_item(&pb, &[("public.url", "https://example.com/a?b=1"), ("public.url-name", "Beispiel")]);
            add_item(&pb, &[("public.utf8-plain-text", "https://example.org/x")]);
            let items = imp::read_items_for_test(&pb);
            let _: () = msg_send![&*pb, releaseGlobally];
            assert_eq!(items.len(), 3, "{items:?}");
            assert!(matches!(&items[0], DropItem::Path(p) if p == &file), "{items:?}");
            assert!(matches!(&items[1], DropItem::Url { url, title } if url == "https://example.com/a?b=1" && title == "Beispiel"));
            assert!(matches!(&items[2], DropItem::Url { url, .. } if url == "https://example.org/x"));
        }
    }
}
