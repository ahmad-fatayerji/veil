//! Which server sharing uses (`network_*` commands in 1.x), behind a seam so
//! tests never reach a server, the Windows credential store or
//! `networking.json`.

use std::sync::Arc;

use futures::{future::BoxFuture, FutureExt};

/// The saved choice; never the credential itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedHosting {
    /// Empty until a server is saved.
    pub server: String,
    pub official: String,
    /// A host credential is saved for `server`.
    pub credential: bool,
}

pub trait HostingBackend: Send + Sync + 'static {
    fn load(&self) -> SavedHosting;
    /// Checks a server, with `credential` or else the saved one.
    fn test(
        &self,
        server: String,
        credential: Option<String>,
    ) -> BoxFuture<'static, Result<(), String>>;
    /// Validates and saves the server (and credential); resolves to the saved server.
    fn configure(
        &self,
        server: String,
        credential: Option<String>,
    ) -> BoxFuture<'static, Result<String, String>>;
    fn forget(&self, server: String) -> BoxFuture<'static, Result<(), String>>;
}

/// The hosting backend in use.
#[derive(Clone)]
pub struct Hosting(pub Arc<dyn HostingBackend>);

impl gpui::Global for Hosting {}

/// The real backend: `veil_net` on the app's tokio runtime. It uses
/// veil-net's own settings folder and the OS credential store.
pub struct NetHosting {
    client: Arc<veil_net::ServerClient>,
}

impl NetHosting {
    pub fn new() -> Self {
        Self {
            client: Arc::new(veil_net::ServerClient::new()),
        }
    }
}

impl Default for NetHosting {
    fn default() -> Self {
        Self::new()
    }
}

fn joined<T: Send + 'static>(
    task: tokio::task::JoinHandle<Result<T, String>>,
) -> BoxFuture<'static, Result<T, String>> {
    async move {
        task.await
            .unwrap_or_else(|_| Err("Could not reach the network service.".into()))
    }
    .boxed()
}

impl HostingBackend for NetHosting {
    fn load(&self) -> SavedHosting {
        let settings = veil_net::load_settings();
        SavedHosting {
            server: settings.server,
            official: settings.official,
            credential: settings.credential,
        }
    }

    fn test(
        &self,
        server: String,
        credential: Option<String>,
    ) -> BoxFuture<'static, Result<(), String>> {
        let client = self.client.clone();
        joined(crate::runtime().spawn(async move {
            client
                .test(&server, credential.as_deref())
                .await
                .map_err(|e| e.to_string())
        }))
    }

    fn configure(
        &self,
        server: String,
        credential: Option<String>,
    ) -> BoxFuture<'static, Result<String, String>> {
        let client = self.client.clone();
        joined(crate::runtime().spawn(async move {
            client
                .configure(&server, credential.as_deref())
                .await
                .map(|settings| settings.server)
                .map_err(|e| e.to_string())
        }))
    }

    fn forget(&self, server: String) -> BoxFuture<'static, Result<(), String>> {
        joined(crate::runtime().spawn_blocking(move || {
            veil_net::Credentials::forget(&server).map_err(|e| e.to_string())
        }))
    }
}
