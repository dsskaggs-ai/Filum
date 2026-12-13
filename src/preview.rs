use crate::files::{Entry, Kind};
use gtk::gdk_pixbuf::Pixbuf;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub enum Preview {
    Image(Pixbuf),
    Text(String),
    Message(String),
}

// Pixbuf is a GTK object. Workers hand back encoded bytes and the UI decodes them.
pub enum Content {
    Image(Vec<u8>),
    Text(String),
    Message(String),
}

impl Content {
    pub fn decode(self) -> Preview {
        match self {
            Self::Image(bytes) => {
                let stream =
                    gtk::gio::MemoryInputStream::from_bytes(&gtk::glib::Bytes::from_owned(bytes));
                Pixbuf::from_stream_at_scale(&stream, 560, 440, true, gtk::gio::Cancellable::NONE)
                    .map_or_else(
                        |error| Preview::Message(format!("Image preview unavailable. {error}")),
                        |pixbuf| {
                            Preview::Image(pixbuf.apply_embedded_orientation().unwrap_or(pixbuf))
                        },
                    )
            }
            Self::Text(text) => Preview::Text(text),
            Self::Message(text) => Preview::Message(text),
        }
    }
}

pub fn read(entry: &Entry) -> Content {
    if !entry.regular {
        return Content::Message(if entry.kind == Kind::Folder {
            "Open this folder to see its contents.".into()
        } else {
            "No inline preview is available for this item.".into()
        });
    }
    let result = match entry.kind {
        Kind::Image => image(&entry.path),
        Kind::Document if entry.extension == "pdf" => render(&entry.path, true),
        Kind::Video => render(&entry.path, false),
        _ => text(&entry.path),
    };
    result.unwrap_or_else(|error| Content::Message(error.to_string()))
}

fn image(path: &Path) -> io::Result<Content> {
    const LIMIT: usize = 24 * 1024 * 1024;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Ok(Content::Message(
            "This image exceeds the 24 MB inline preview limit.".into(),
        ));
    }
    Ok(Content::Image(bytes))
}

fn text(path: &Path) -> io::Result<Content> {
    const LIMIT: usize = 64 * 1024;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    let clipped = bytes.len() > LIMIT;
    bytes.truncate(LIMIT);
    if clipped {
        if let Err(error) = std::str::from_utf8(&bytes) {
            if error.error_len().is_none() {
                bytes.truncate(error.valid_up_to());
            }
        }
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(Content::Message(
            "No inline preview is available for this format.".into(),
        ));
    };
    if text
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\t' | '\r'))
    {
        return Ok(Content::Message(
            "No inline preview is available for this format.".into(),
        ));
    }
    let text = text.trim_start_matches('\u{feff}');
    if text.is_empty() {
        return Ok(Content::Message("This file is empty.".into()));
    }
    Ok(Content::Text(if clipped {
        format!("{text}\n\n… Preview limited to 64 KB")
    } else {
        text.into()
    }))
}

fn render(path: &Path, pdf: bool) -> io::Result<Content> {
    let directory = tempfile::tempdir()?;
    let output = directory.path().join("preview.png");
    let (program, mut command) = if pdf {
        let mut command = Command::new("pdftoppm");
        command
            .args([
                "-f",
                "1",
                "-l",
                "1",
                "-singlefile",
                "-scale-to",
                "700",
                "-png",
            ])
            .arg(path)
            .arg(directory.path().join("preview"));
        ("pdftoppm (poppler)", command)
    } else {
        let mut command = Command::new("ffmpeg");
        command
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ])
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                "scale=560:440:force_original_aspect_ratio=decrease",
                "-threads",
                "1",
            ])
            .arg(&output);
        ("ffmpeg", command)
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                io::Error::other(format!("Install {program} to enable this preview."))
            } else {
                error
            }
        })?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                fs::read(output).map(Content::Image)
            } else {
                Ok(Content::Message("This file could not be rendered.".into()))
            };
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Content::Message(
                "This preview took too long to load.".into(),
            ));
        }
        thread::sleep(Duration::from_millis(40));
    }
}
