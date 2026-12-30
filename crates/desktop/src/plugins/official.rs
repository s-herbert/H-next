//! Native plugins use ordinary Rust modules shipped in the desktop build.
//! Like executables, they receive fresh durable identities. A suite stages
//! registrations before committing its settings and retiring old owners.
use h_call::store::{Result, Store};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub(crate) struct Activations(BTreeMap<&'static str, u64>);

impl Activations {
    pub fn get(&self, package: &str) -> Option<u64> {
        self.0.get(package).copied()
    }
    pub fn owns(&self, id: u64) -> bool {
        self.0.values().any(|v| *v == id)
    }
    pub fn prepare(
        &self,
        db: &mut Store,
        packages: impl IntoIterator<Item = &'static str>,
    ) -> Result<(Self, Vec<u64>)> {
        let mut next = Self::default();
        for name in packages {
            let id = match self.get(name) {
                Some(id) => id,
                None => db.next_activation()?,
            };
            next.0.insert(name, id);
        }
        let retired = self
            .0
            .iter()
            .filter_map(|(k, &id)| (!next.0.contains_key(k)).then_some(id))
            .collect();
        Ok((next, retired))
    }
}
