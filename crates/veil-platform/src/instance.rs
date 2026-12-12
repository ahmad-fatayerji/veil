//! Single-instance launch forwarding. Arguments exclude argv[0].
use tokio::sync::mpsc;

pub enum Instance {
    Primary(mpsc::Receiver<Vec<String>>),
    Forwarded,
    Failed(std::io::Error),
}

fn isolated(test_dir: bool, force: bool) -> bool {
    cfg!(debug_assertions) && test_dir && !force
}

pub fn acquire(args: &[String]) -> Instance {
    let dir = std::env::var_os("VEIL_TEST_SETTINGS_DIR");
    if isolated(
        dir.is_some(),
        std::env::var_os("VEIL_TEST_SINGLE_INSTANCE").is_some(),
    ) {
        return Instance::Primary(mpsc::channel(1).1);
    }
    #[cfg(windows)]
    {
        let name = "dev.veil.desktop".to_string();
        #[cfg(debug_assertions)]
        let name = if let Some(dir) = dir {
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            dir.hash(&mut hash);
            format!("{name}.{:x}", hash.finish())
        } else {
            name
        };
        windows::acquire(&name, args).unwrap_or_else(Instance::Failed)
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        Instance::Primary(mpsc::channel(1).1)
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        io::{self, Error},
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr::{null, null_mut},
        time::Duration,
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
        time::{sleep, timeout},
    };
    use windows_sys::Win32::{
        Foundation::{GetLastError, LocalFree, ERROR_ALREADY_EXISTS, HANDLE},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            },
            GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        },
        System::{
            Pipes::GetNamedPipeServerProcessId,
            Threading::{
                CreateMutexW, GetCurrentProcess, OpenProcess, OpenProcessToken,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::WindowsAndMessaging::AllowSetForegroundWindow,
    };
    const LIMIT: usize = 256 * 1024;
    const WAIT: Duration = Duration::from_secs(5);
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn sid(process: HANDLE) -> io::Result<String> {
        // The token buffer is pointer-aligned and owns the SID until conversion.
        unsafe {
            let mut token = null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return Err(Error::last_os_error());
            }
            let token = OwnedHandle::from_raw_handle(token);
            let mut size = 0;
            GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size);
            let mut buf = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
            if size == 0
                || GetTokenInformation(
                    token.as_raw_handle(),
                    TokenUser,
                    buf.as_mut_ptr().cast(),
                    size,
                    &mut size,
                ) == 0
            {
                return Err(Error::last_os_error());
            }
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut raw = null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut raw) == 0 {
                return Err(Error::last_os_error());
            }
            let mut len = 0;
            while *raw.add(len) != 0 {
                len += 1
            }
            let result = String::from_utf16_lossy(std::slice::from_raw_parts(raw, len));
            LocalFree(raw.cast());
            Ok(result)
        }
    }

    fn listen(name: &str, user: &str, first: bool) -> io::Result<NamedPipeServer> {
        // Protected DACL, local clients only. Keep one listener alive while the
        // previous connection finishes so there is no gap between launches.
        let acl = wide(&format!("D:P(A;;GA;;;{user})"));
        unsafe {
            let mut descriptor = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(Error::last_os_error());
            }
            let mut attrs = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let result = ServerOptions::new()
                .first_pipe_instance(first)
                .max_instances(2)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    name,
                    (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
                );
            LocalFree(descriptor);
            result
        }
    }

    async fn receive(pipe: &mut NamedPipeServer, tx: &mpsc::Sender<Vec<String>>) -> io::Result<()> {
        let n = pipe.read_u32().await? as usize;
        if n > LIMIT {
            return Err(Error::other("Launch request too large"));
        }
        let mut buf = vec![0; n];
        pipe.read_exact(&mut buf).await?;
        let args = serde_json::from_slice(&buf)?;
        tx.send(args).await.map_err(Error::other)?;
        pipe.write_u8(1).await?;
        // Wait for the client to see the acknowledgement before disconnecting.
        let _ = pipe.read_u8().await;
        Ok(())
    }

    async fn forward(name: &str, user: &str, args: &[String]) -> io::Result<()> {
        let bytes = serde_json::to_vec(args)?;
        if bytes.len() > LIMIT {
            return Err(Error::other("Launch request too large"));
        }
        let mut pipe = loop {
            match ClientOptions::new().open(name) {
                Ok(p) => break p,
                Err(e) if matches!(e.raw_os_error(), Some(2 | 231)) => {
                    sleep(Duration::from_millis(25)).await
                }
                Err(e) => return Err(e),
            }
        };
        // Do not hand invitation links to a pipe owned by another user.
        unsafe {
            let mut pid = 0;
            if GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) == 0 {
                return Err(Error::last_os_error());
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return Err(Error::last_os_error());
            }
            let process = OwnedHandle::from_raw_handle(process);
            if sid(process.as_raw_handle())? != user {
                return Err(Error::other("Wrong pipe owner"));
            }
            AllowSetForegroundWindow(pid);
        }
        pipe.write_u32(bytes.len() as u32).await?;
        pipe.write_all(&bytes).await?;
        if pipe.read_u8().await? != 1 {
            return Err(Error::other("Launch not acknowledged"));
        }
        Ok(())
    }

    pub(super) fn acquire(name: &str, args: &[String]) -> io::Result<Instance> {
        let user = sid(unsafe { GetCurrentProcess() })?;
        let pipe_name = format!(r"\\.\pipe\{name}.{user}");
        let mutex_name = wide(&format!(r"Local\{name}"));
        let (mutex, exists) = unsafe {
            let raw = CreateMutexW(null(), 0, mutex_name.as_ptr());
            if raw.is_null() {
                return Err(Error::last_os_error());
            }
            (
                OwnedHandle::from_raw_handle(raw),
                GetLastError() == ERROR_ALREADY_EXISTS,
            )
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        if exists {
            if args != ["--autostart"] {
                rt.block_on(async { timeout(WAIT, forward(&pipe_name, &user, args)).await })??;
            }
            return Ok(Instance::Forwarded);
        }
        let mut pipe = {
            let _guard = rt.enter();
            listen(&pipe_name, &user, true)?
        };
        let (tx, rx) = mpsc::channel(32);
        std::thread::Builder::new()
            .name("veil-launch".into())
            .spawn(move || {
                let _mutex = mutex;
                rt.block_on(async move {
                    loop {
                        tokio::select! {
                            _=tx.closed()=>break,
                            connected=pipe.connect()=>if connected.is_err(){break}
                        }
                        // A fresh instance also avoids reusing buffered input or
                        // the previous connection's EOF after a disconnect.
                        let Ok(next) = listen(&pipe_name, &user, false) else {
                            break;
                        };
                        let _ = timeout(WAIT, receive(&mut pipe, &tx)).await;
                        pipe = next;
                    }
                });
            })?;
        Ok(Instance::Primary(rx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_settings_dir_allows_multiple_instances() {
        assert_eq!(isolated(true, false), cfg!(debug_assertions));
        assert!(!isolated(true, true));
        assert!(!isolated(false, false));
    }
    #[cfg(windows)]
    #[test]
    fn second_instance_forwards_args() {
        const CHILD: &str = "VEIL_INSTANCE_TEST_CHILD";
        if let Ok(name) = std::env::var(CHILD) {
            for value in [
                "--autostart",
                "veil://join/first",
                "veil://join/second",
                "notes.md",
            ] {
                assert!(matches!(
                    windows::acquire(&name, &[value.into()]).unwrap(),
                    Instance::Forwarded
                ));
            }
            return;
        }
        let name = format!("veil-test-{}", std::process::id());
        let Instance::Primary(mut rx) = windows::acquire(&name, &[]).unwrap() else {
            panic!()
        };
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "instance::tests::second_instance_forwards_args"])
            .env(CHILD, name)
            .status()
            .unwrap();
        assert!(child.success());
        for value in ["veil://join/first", "veil://join/second", "notes.md"] {
            assert_eq!(rx.try_recv().unwrap(), [value]);
        }
        assert!(rx.try_recv().is_err());
    }
}
