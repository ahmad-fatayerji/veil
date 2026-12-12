//! The files setup carries. Only a build with the `payload` feature has them;
//! the same program without them is the uninstaller.

use crate::engine::install::Payload;

/// The embedded files, or `None` in the uninstaller.
pub fn embedded() -> Option<&'static dyn Payload> {
    #[cfg(feature = "payload")]
    {
        Some(&embedded::Embedded)
    }
    #[cfg(not(feature = "payload"))]
    {
        None
    }
}

#[cfg(feature = "payload")]
mod embedded {
    use std::io::{self, Read, Write};

    use crate::engine::install::Payload;

    static APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.zst"));
    static UNINSTALLER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/uninstall.zst"));

    pub struct Embedded;

    impl Payload for Embedded {
        fn app_size(&self) -> u64 {
            env!("VEIL_SETUP_APP_SIZE").parse().expect("payload size")
        }

        fn write_app(&self, to: &mut dyn Write, on: &mut dyn FnMut(u64)) -> io::Result<()> {
            let mut decoder = zstd::Decoder::new(APP)?;
            let mut buffer = vec![0; 1 << 20];
            let mut done = 0u64;
            loop {
                let read = decoder.read(&mut buffer)?;
                if read == 0 {
                    return Ok(());
                }
                to.write_all(&buffer[..read])?;
                done += read as u64;
                on(done);
            }
        }

        fn write_uninstaller(&self, to: &mut dyn Write) -> io::Result<()> {
            zstd::stream::copy_decode(UNINSTALLER, to)
        }
    }
}
