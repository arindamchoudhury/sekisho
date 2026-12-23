//! What each server is called on an environment's endpoint (D257).

use std::collections::{HashMap, HashSet};

/// Sekisho's own target.
pub(super) const OWN: &str = "sekisho";

/// The target of each `(source, entry name)`, in the order given, which
/// never changes a name. A server is called its entry's name, or
/// `<name>-<source>` where that is taken. Refused with the reason when
/// names still clash. This is the only place names are worked out.
pub fn targets(servers: &[(&str, &str)]) -> Result<Vec<String>, String> {
    named("MCP servers", servers)
}

/// [`targets`] for one kind of entry, `what` in the plural, as the clash
/// message calls it: A2A agents are named the same way as servers (D257).
pub fn named(what: &str, servers: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for (_, name) in servers {
        *uses.entry(name).or_default() += 1;
    }
    let targets: Vec<String> = servers
        .iter()
        .map(|(source, name)| {
            if uses[name] > 1 || *name == OWN {
                format!("{name}-{source}")
            } else {
                (*name).to_owned()
            }
        })
        .collect();
    let mut seen = HashSet::from([OWN]);
    let mut clashes: Vec<&str> = targets
        .iter()
        .map(String::as_str)
        .filter(|t| !seen.insert(t))
        .collect();
    clashes.sort_unstable();
    clashes.dedup();
    if clashes.is_empty() {
        Ok(targets)
    } else {
        Err(format!(
            "two {what} would both be called {}: rename one in its catalog, \
             or list only one",
            clashes.join(", ")
        ))
    }
}
