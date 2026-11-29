//! The apps this node knows, by name. An app is added on its first request,
//! if the catalog has it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::app::App;
use crate::catalog::Catalog;

pub struct Registry {
    apps: Mutex<HashMap<String, Arc<App>>>,
    pub catalog: Arc<dyn Catalog>,
    next_id: AtomicU64,
}

impl Registry {
    pub fn new(catalog: Arc<dyn Catalog>) -> Registry {
        Registry { apps: Mutex::new(HashMap::new()), catalog, next_id: AtomicU64::new(1) }
    }

    /// Known apps need no catalog lookup; a new name is looked up once.
    pub fn get(&self, name: &str) -> Option<Arc<App>> {
        if let Some(a) = self.apps.lock().unwrap().get(name) {
            return Some(a.clone());
        }
        if !self.catalog.exists(name) {
            return None;
        }
        let mut apps = self.apps.lock().unwrap();
        let app = apps
            .entry(name.to_string())
            .or_insert_with(|| Arc::new(App::new(name.to_string(), self.next_id.fetch_add(1, Ordering::Relaxed))));
        Some(app.clone())
    }

    /// Forgets an app whose artifact is gone (only this exact App).
    pub fn forget(&self, app: &Arc<App>) {
        app.mark_removed();
        let mut apps = self.apps.lock().unwrap();
        if apps.get(app.name()).is_some_and(|a| Arc::ptr_eq(a, app)) {
            apps.remove(app.name());
        }
    }

    /// All known apps, sorted by name.
    pub fn all(&self) -> Vec<Arc<App>> {
        let mut v: Vec<Arc<App>> = self.apps.lock().unwrap().values().cloned().collect();
        v.sort_by(|a, b| a.name().cmp(b.name()));
        v
    }

    /// Names in the catalog (for error messages and the banner).
    pub fn available(&self) -> Vec<String> {
        self.catalog.names()
    }
}
