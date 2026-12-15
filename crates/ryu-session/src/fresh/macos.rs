//! File events on macOS through FSEvents directly (ryucad 39, #1389).
//!
//! notify 8's FSEvents backend drops each event's ID and keeps its stream
//! to itself, so a watch could neither flush the stream nor tell an event
//! that came late from a new one. This watcher keeps both. It makes one
//! stream over the project and the markers' folder, created once (notify
//! stopped and restarted its stream for each path it added), with
//! notify's flags (file events, latency 0, no defer) and nothing more
//! (39.A's `MarkSelf` changed nothing measured; ryucad 39.B). The stream
//! runs on a run loop thread of its own, as notify's did. Unlike notify,
//! stopping it purges no event history
//! (`FSEventsPurgeEventsForDeviceUpToEventId` purges the whole device's,
//! not the stream's).

use super::{Origin, Raw};
use objc2_core_foundation as cf;
use objc2_core_services as fs;
use std::ffi::{CStr, OsStr, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::{Mutex, mpsc};
use std::thread::JoinHandle;

/// notify's flags, and nothing more.
const FLAGS: fs::FSEventStreamCreateFlags =
    fs::kFSEventStreamCreateFlagFileEvents | fs::kFSEventStreamCreateFlagNoDefer;

/// Events were lost, or IDs wrapped: every file must be checked.
const DROPPED: fs::FSEventStreamEventFlags = fs::kFSEventStreamEventFlagMustScanSubDirs
    | fs::kFSEventStreamEventFlagUserDropped
    | fs::kFSEventStreamEventFlagKernelDropped
    | fs::kFSEventStreamEventFlagEventIdsWrapped;

/// A watched folder itself moved, or a volume came or went.
const GONE: fs::FSEventStreamEventFlags = fs::kFSEventStreamEventFlagRootChanged
    | fs::kFSEventStreamEventFlagMount
    | fs::kFSEventStreamEventFlagUnmount;

/// What one event says, read from its flags as the watch needs it:
/// nothing for the end of history (never asked for), an overflow for
/// events dropped or IDs wrapped, a failure (a full check) for a root or
/// volume change, and otherwise the path.
fn read(flags: fs::FSEventStreamEventFlags, path: &Path) -> Option<Raw<'_>> {
    if flags & fs::kFSEventStreamEventFlagHistoryDone != 0 {
        None
    } else if flags & DROPPED != 0 {
        Some(Raw::Overflow)
    } else if flags & GONE != 0 {
        Some(Raw::Failed)
    } else {
        Some(Raw::Path(path))
    }
}

type Handler = Box<dyn FnMut(Raw, Origin) + Send>;

/// The stream's context: its handler behind a lock, since a flush may run
/// the callback on the flushing thread while the run loop's thread runs it
/// too.
struct Context(Mutex<Handler>);

/// Frees the context when FSEvents releases the stream.
unsafe extern "C-unwind" fn release(info: *const c_void) {
    // SAFETY: `info` is the `Box<Context>` `Watcher::start` leaked, and
    // FSEvents releases it once, with the stream.
    drop(unsafe { Box::from_raw(info.cast_mut().cast::<Context>()) });
}

unsafe extern "C-unwind" fn callback(
    _stream: fs::ConstFSEventStreamRef,
    info: *mut c_void,
    count: usize,
    paths: NonNull<c_void>,
    flags: NonNull<fs::FSEventStreamEventFlags>,
    ids: NonNull<fs::FSEventStreamEventId>,
) {
    // SAFETY: `info` is the stream's `Context`, alive until the stream is
    // released; without `kFSEventStreamCreateFlagUseCFTypes`, `paths` is
    // `count` C strings, and `flags` and `ids` hold `count` values each.
    let context = unsafe { &*info.cast::<Context>() };
    let paths = paths.as_ptr().cast::<*const c_char>();
    let mut on = context.0.lock().unwrap_or_else(|p| p.into_inner());
    for i in 0..count {
        // SAFETY: as above, `i < count`.
        let (path, flag, id) = unsafe {
            (
                CStr::from_ptr(*paths.add(i)),
                *flags.as_ptr().add(i),
                *ids.as_ptr().add(i),
            )
        };
        let path = Path::new(OsStr::from_bytes(path.to_bytes()));
        if let Some(raw) = read(flag, path) {
            on(raw, Origin { id, flags: flag });
        }
    }
}

/// A stream ref, moved to the thread that runs it.
struct Stream(fs::FSEventStreamRef);
// SAFETY: the run loop thread alone schedules, starts, stops and releases
// the stream; other threads only flush it, which FSEvents allows.
unsafe impl Send for Stream {}

/// The run loop the stream is scheduled on, to stop it when dropped.
struct Loop(cf::CFRetained<cf::CFRunLoop>);
// SAFETY: a CFRunLoop may be asked whether it waits, and stopped, from any
// thread (Apple's thread safety summary), as notify does.
unsafe impl Send for Loop {}

/// One FSEvents stream over some folders, recursively, its events handed
/// on with their IDs.
pub(super) struct Watcher {
    stream: fs::FSEventStreamRef,
    run_loop: Loop,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: `flush` is the only call on the stream from outside its thread,
// and FSEvents allows it from any; dropping takes `&mut self`.
unsafe impl Send for Watcher {}
unsafe impl Sync for Watcher {}

impl Watcher {
    /// Watches `folders` (canonical paths) and everything under them,
    /// handing each event to `on` with its origin.
    pub(super) fn start(
        folders: &[&Path],
        on: impl FnMut(Raw, Origin) + Send + 'static,
    ) -> Result<Watcher, String> {
        let mut names = Vec::with_capacity(folders.len());
        for f in folders {
            let s = f
                .to_str()
                .ok_or_else(|| format!("{}: not UTF-8", f.display()))?;
            names.push(cf::CFString::from_str(s));
        }
        let names = cf::CFArray::from_retained_objects(&names);
        let info = Box::into_raw(Box::new(Context(Mutex::new(Box::new(on)))));
        let mut context = fs::FSEventStreamContext {
            version: 0,
            info: info.cast(),
            retain: None,
            release: Some(release),
            copyDescription: None,
        };
        // SAFETY: the callback reads `info` as the `Context` it is;
        // FSEvents copies `context` and keeps `info` until it releases the
        // stream, when `release` frees it.
        let stream = unsafe {
            fs::FSEventStreamCreate(
                None,
                Some(callback),
                &mut context,
                names.as_opaque(),
                fs::kFSEventStreamEventIdSinceNow,
                0.0,
                FLAGS,
            )
        };
        if stream.is_null() {
            // SAFETY: no stream took the context.
            drop(unsafe { Box::from_raw(info) });
            return Err("FSEventStreamCreate failed".to_owned());
        }
        let (tx, rx) = mpsc::channel();
        let moved = Stream(stream);
        let thread = match std::thread::Builder::new()
            .name("ryu-session fsevents".to_owned())
            .spawn(move || run(moved, &tx))
        {
            Ok(t) => t,
            Err(e) => {
                // SAFETY: never scheduled or started; released once.
                unsafe { fs::FSEventStreamRelease(stream) };
                return Err(e.to_string());
            }
        };
        match rx.recv() {
            Ok(Ok(run_loop)) => Ok(Watcher {
                stream,
                run_loop,
                thread: Some(thread),
            }),
            Ok(Err(why)) => {
                let _ = thread.join();
                Err(why)
            }
            Err(_) => {
                let _ = thread.join();
                Err("the FSEvents thread ended before it started".to_owned())
            }
        }
    }
}

impl Watcher {
    /// Hands over every event FSEvents holds for the stream: when it
    /// returns, the callback has had each one that occurred before the call
    /// (`FSEventStreamFlushSync`). The caller must hold no lock the handler
    /// takes: the callback may run on this thread.
    pub(super) fn flush(&self) {
        // SAFETY: started, and released only once the watcher is dropped.
        unsafe { fs::FSEventStreamFlushSync(self.stream) }
    }
}

/// The stream's thread: schedules and starts the stream on this thread's
/// run loop, says so, runs the loop until the watcher is dropped, then
/// stops, invalidates and releases the stream.
fn run(stream: Stream, ready: &mpsc::Sender<Result<Loop, String>>) {
    let Some(run_loop) = cf::CFRunLoop::current() else {
        // SAFETY: never scheduled or started; released once.
        unsafe { fs::FSEventStreamRelease(stream.0) };
        let _ = ready.send(Err("no run loop for the FSEvents thread".to_owned()));
        return;
    };
    // SAFETY: CoreFoundation's own constant.
    let mode =
        unsafe { cf::kCFRunLoopDefaultMode }.expect("CoreFoundation's default run loop mode");
    // SAFETY: the stream is this thread's until it is released below.
    unsafe { schedule(stream.0, &run_loop, mode) };
    // SAFETY: scheduled above.
    if !unsafe { fs::FSEventStreamStart(stream.0) } {
        // SAFETY: scheduled, not started; invalidated and released once.
        unsafe {
            fs::FSEventStreamInvalidate(stream.0);
            fs::FSEventStreamRelease(stream.0);
        }
        let _ = ready.send(Err("FSEventStreamStart failed".to_owned()));
        return;
    }
    let _ = ready.send(Ok(Loop(run_loop)));
    cf::CFRunLoop::run();
    // SAFETY: started above; stopped, invalidated and released once.
    unsafe {
        fs::FSEventStreamStop(stream.0);
        fs::FSEventStreamInvalidate(stream.0);
        fs::FSEventStreamRelease(stream.0);
    }
}

/// Schedules `stream` on `run_loop`. `FSEventStreamSetDispatchQueue`, its
/// replacement, would bring dispatch2 into every daemon's build for
/// nothing (design 1233).
///
/// # Safety
///
/// `stream` is a live stream no other thread schedules.
#[allow(deprecated)]
unsafe fn schedule(stream: fs::FSEventStreamRef, run_loop: &cf::CFRunLoop, mode: &cf::CFString) {
    // SAFETY: the caller's.
    unsafe { fs::FSEventStreamScheduleWithRunLoop(stream, run_loop, mode) }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // A stop asked for before the loop runs is lost: wait until it
        // waits, as notify did.
        while !self.run_loop.0.is_waiting() {
            std::thread::yield_now();
        }
        self.run_loop.0.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::time::Duration;

    #[test]
    fn flags_are_read_as_the_watch_needs() {
        let p = Path::new("/p/a.json");
        let file = fs::kFSEventStreamEventFlagItemModified | fs::kFSEventStreamEventFlagItemIsFile;
        assert!(matches!(read(file, p), Some(Raw::Path(q)) if q == p));
        for dropped in [
            fs::kFSEventStreamEventFlagMustScanSubDirs,
            fs::kFSEventStreamEventFlagMustScanSubDirs | fs::kFSEventStreamEventFlagUserDropped,
            fs::kFSEventStreamEventFlagMustScanSubDirs | fs::kFSEventStreamEventFlagKernelDropped,
            fs::kFSEventStreamEventFlagEventIdsWrapped,
        ] {
            assert!(
                matches!(read(dropped, p), Some(Raw::Overflow)),
                "{dropped:#x}"
            );
        }
        for gone in [
            fs::kFSEventStreamEventFlagRootChanged,
            fs::kFSEventStreamEventFlagMount,
            fs::kFSEventStreamEventFlagUnmount,
        ] {
            assert!(matches!(read(gone, p), Some(Raw::Failed)), "{gone:#x}");
        }
        assert!(read(fs::kFSEventStreamEventFlagHistoryDone, p).is_none());
    }

    /// A watcher on a fresh folder; each path event and its origin sent on.
    pub(super) fn watched() -> (
        tempfile::TempDir,
        std::path::PathBuf,
        Watcher,
        Receiver<(std::path::PathBuf, Origin)>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (tx, rx) = channel();
        let w = Watcher::start(&[&root], move |raw, from| {
            if let Raw::Path(p) = raw {
                let _ = tx.send((p.to_path_buf(), from));
            }
        })
        .unwrap();
        (dir, root, w, rx)
    }

    /// The stream asks for notify's flags and nothing more. 39.A added
    /// `MarkSelf`; ryuplm's debug script, interleaved, missed an outside
    /// `git checkout` restore at the next request in 8 runs of 10 with
    /// notify's watcher, 7 with `MarkSelf` and 8 without it (ryucad 39.B,
    /// #1435): the flag bought nothing but the own-event mark.
    #[test]
    fn the_stream_asks_for_notify_s_flags_only() {
        assert_eq!(
            FLAGS,
            fs::kFSEventStreamCreateFlagFileEvents | fs::kFSEventStreamCreateFlagNoDefer
        );
    }

    /// #1389: every event has an ID, and the IDs grow.
    #[test]
    fn events_carry_ids_that_grow() {
        let (_d, root, _w, rx) = watched();
        let mut last = 0;
        for k in 0..5 {
            let f = root.join(format!("f{k}"));
            std::fs::write(&f, "1").unwrap();
            loop {
                let (p, from) = rx
                    .recv_timeout(Duration::from_secs(10))
                    .expect("an event within 10 s");
                assert!(from.id > last, "{p:?}: id {} after {last}", from.id);
                last = from.id;
                if p == f {
                    break;
                }
            }
        }
    }

    /// ryucad 40: each event carries its flags, for the trace: a new file
    /// is a created file.
    #[test]
    fn events_carry_their_flags() {
        let (_d, root, _w, rx) = watched();
        let f = root.join("new.json");
        std::fs::write(&f, "1").unwrap();
        loop {
            let (p, from) = rx
                .recv_timeout(Duration::from_secs(10))
                .expect("an event within 10 s");
            if p == f {
                assert_ne!(
                    from.flags & fs::kFSEventStreamEventFlagItemIsFile,
                    0,
                    "{from:?}"
                );
                assert_ne!(
                    from.flags & fs::kFSEventStreamEventFlagItemCreated,
                    0,
                    "{from:?}"
                );
                break;
            }
        }
    }

    /// The handler goes with the stream: once the watcher is dropped, its
    /// channel closes. Events FSEvents queued before the drop may come
    /// first (the folder's own, #1530), so they are drained until it does.
    #[test]
    fn a_dropped_watcher_releases_its_handler() {
        let (_d, _root, w, rx) = watched();
        drop(w);
        let until = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            match rx.recv_timeout(left) {
                Ok(_) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("the handler outlived its watcher"),
            }
        }
    }

    /// Dropped while events pour in, the watcher stops its loop, joins its
    /// thread and releases its handler.
    #[test]
    fn a_watcher_dropped_while_busy_stops() {
        let (_d, root, w, rx) = watched();
        let writer = std::thread::spawn(move || {
            for k in 0..2000 {
                std::fs::write(root.join(format!("f{}", k % 50)), k.to_string()).unwrap();
            }
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("an event within 10 s");
        drop(w);
        writer.join().unwrap();
        loop {
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(_) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("the handler outlived its watcher"),
            }
        }
    }

    /// `flush` returns while events pour in, and the run loop's thread
    /// keeps handing them over: neither waits on the other.
    #[test]
    fn flush_neither_blocks_nor_deadlocks() {
        let (_d, root, w, rx) = watched();
        let writer = std::thread::spawn(move || {
            for k in 0..2000 {
                std::fs::write(root.join(format!("f{}", k % 50)), k.to_string()).unwrap();
            }
        });
        for _ in 0..200 {
            w.flush();
        }
        writer.join().unwrap();
        w.flush();
        assert!(rx.try_iter().count() > 0);
    }
}
