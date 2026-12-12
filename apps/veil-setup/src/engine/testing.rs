//! Isolated preview layouts for tests: a fresh registry root and temp folder,
//! both removed on drop.

use crate::layout::Layout;

pub struct Sandbox {
    pub layout: Layout,
    _temp: tempfile::TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let id = format!("test-{}-{nanos}", std::process::id());
        let layout = Layout::preview(&id, temp.path());
        Self {
            layout,
            _temp: temp,
        }
    }

    pub fn key(&self, path: &str) -> Option<windows_registry::Key> {
        windows_registry::CURRENT_USER
            .open(format!("{}\\{path}", self.layout.root))
            .ok()
    }

    pub fn string(&self, path: &str, name: &str) -> Option<String> {
        self.key(path)?.get_string(name).ok()
    }

    pub fn dword(&self, path: &str, name: &str) -> Option<u32> {
        self.key(path)?.get_u32(name).ok()
    }

    pub fn set(&self, path: &str, name: &str, value: &str) {
        windows_registry::CURRENT_USER
            .create(format!("{}\\{path}", self.layout.root))
            .unwrap()
            .set_string(name, value)
            .unwrap();
    }

    pub fn root_exists(&self) -> bool {
        windows_registry::CURRENT_USER
            .open(&self.layout.root)
            .is_ok()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = windows_registry::CURRENT_USER.remove_tree(&self.layout.root);
    }
}
