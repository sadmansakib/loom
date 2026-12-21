use super::*;

impl App {
    pub(super) fn account_activate(&mut self, provider: &str, label: &str) {
        match loom_core::engine::auth::Auth::open(&self.config.db_path) {
            Ok(auth) => match auth.activate(provider, label) {
                Ok(_) => {
                    self.notice = Some(format!(
                        "switched {provider} to {label} (next task uses it)"
                    ));
                }
                Err(error) => self.notice = Some(format!("switch failed: {error}")),
            },
            Err(error) => self.notice = Some(format!("switch failed: {error}")),
        }
        if let Ok(auth) = loom_core::engine::auth::Auth::open(&self.config.db_path)
            && let Some(screen) = self.accounts.as_mut()
        {
            screen.accounts = auth.list(None).unwrap_or_default();
        }
    }

    pub(super) fn account_remove(&mut self, provider: &str, label: &str) {
        match loom_core::engine::auth::Auth::open(&self.config.db_path) {
            Ok(auth) => match auth.remove(provider, label) {
                Ok(_) => self.notice = Some(format!("removed {label} from {provider}")),
                Err(error) => self.notice = Some(format!("remove failed: {error}")),
            },
            Err(error) => self.notice = Some(format!("remove failed: {error}")),
        }
        if let Ok(auth) = loom_core::engine::auth::Auth::open(&self.config.db_path)
            && let Some(screen) = self.accounts.as_mut()
        {
            screen.accounts = auth.list(None).unwrap_or_default();
            screen.selected = 0;
        }
    }

    pub(super) async fn account_add(
        &mut self,
        provider: String,
        label: String,
        base_url: String,
        key: String,
        method: loom_core::engine::auth::Method,
        command: Option<String>,
    ) {
        // Environment credentials are never stored (ADR-009): the
        // key already exists in the process, so only verify.
        let saved = if method == loom_core::engine::auth::Method::Environment {
            Ok(())
        } else {
            let spec = loom_core::engine::auth::LoginSpec {
                provider: provider.clone(),
                label: Some(label.clone()),
                method,
                command,
                secret: (method == loom_core::engine::auth::Method::Key).then_some(key),
            };
            loom_core::engine::auth::Auth::open(&self.config.db_path)
                .and_then(|auth| auth.login(spec))
                .map(|_| ())
        };
        match saved {
            Ok(()) => {
                let registry_error = if base_url.is_empty() {
                    None
                } else {
                    let mut registry =
                        loom_core::engine::registry::ProviderRegistry::load(&self.config.db_path);
                    registry.upsert(
                        &provider,
                        loom_core::engine::registry::RegistryEntry {
                            base_url: base_url.clone(),
                            models_url: None,
                            headers: std::collections::BTreeMap::new(),
                        },
                    );
                    registry.save(&self.config.db_path).err()
                };
                // J4 asks the endpoint for its catalog for real:
                // this is the same request the first task will make.
                let mut probe = self.config.clone();
                probe.provider.clone_from(&provider);
                probe.account =
                    (method != loom_core::engine::auth::Method::Environment).then(|| label.clone());
                probe.catalog = None;
                probe.base_url = (!base_url.is_empty()).then(|| base_url.clone());
                let verified = loom_core::Engine::resolve_catalog(probe).await;
                if let Some(screen) = self.accounts.as_mut() {
                    match verified {
                        Ok(probed) => {
                            screen.discovered = discovered_models(probed.catalog.as_ref());
                            screen.verify = Some((
                                true,
                                registry_error.map_or_else(
                                    || format!("{provider} · {label}"),
                                    |error| format!("saved, registry write failed: {error}"),
                                ),
                            ));
                        }
                        Err(error) => {
                            screen.verify = Some((false, error.to_string()));
                        }
                    }
                }
            }
            Err(error) => {
                if let Some(screen) = self.accounts.as_mut() {
                    screen.verify = Some((false, error.to_string()));
                }
            }
        }
    }

    pub(super) fn account_continue(
        &mut self,
        provider: &str,
        account: Option<String>,
        model: &str,
    ) {
        self.accounts = None;
        provider.clone_into(&mut self.config.provider);
        self.config.account = account;
        if model.starts_with("declare") {
            self.config.model.clear();
            self.picker = true;
        } else {
            model.clone_into(&mut self.config.model);
            self.picker = false;
            self.notice = Some(format!(
                "saved {provider} · {model} — describe a task to start"
            ));
        }
        save_prefs(&self.config);
    }
}
