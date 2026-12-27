//! PTY alacritty z podsłuchem: czytany strumień przechodzi przez [`Scanner`].

use std::fs::File;
use std::io::{self, Read};
use std::sync::Arc;

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::tty::{ChildEvent, EventedPty, EventedReadWrite, Pty};
use futures_channel::mpsc::UnboundedSender;
use polling::{Event, PollMode, Poller};

use super::TerminalEvent;
use super::osc::Scanner;

pub struct Reader {
    file: File,
    scanner: Scanner,
    tx: UnboundedSender<TerminalEvent>,
    events: Vec<super::osc::ShellEvent>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.scanner.feed(&buf[..n], &mut self.events);
        for ev in self.events.drain(..) {
            let _ = self.tx.unbounded_send(TerminalEvent::Shell(ev));
        }
        Ok(n)
    }
}

pub struct TeePty {
    pty: Pty,
    reader: Reader,
}

impl TeePty {
    pub fn new(pty: Pty, tx: UnboundedSender<TerminalEvent>) -> io::Result<Self> {
        let file = pty.file().try_clone()?;
        Ok(Self { pty, reader: Reader { file, scanner: Scanner::default(), tx, events: Vec::new() } })
    }
}

impl EventedReadWrite for TeePty {
    type Reader = Reader;
    type Writer = File;

    unsafe fn register(&mut self, poll: &Arc<Poller>, interest: Event, mode: PollMode) -> io::Result<()> {
        unsafe { self.pty.register(poll, interest, mode) }
    }

    fn reregister(&mut self, poll: &Arc<Poller>, interest: Event, mode: PollMode) -> io::Result<()> {
        self.pty.reregister(poll, interest, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Reader {
        &mut self.reader
    }

    fn writer(&mut self) -> &mut File {
        self.pty.writer()
    }
}

impl EventedPty for TeePty {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl OnResize for TeePty {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }
}
