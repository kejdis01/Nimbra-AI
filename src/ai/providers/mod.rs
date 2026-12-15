//! The providers Nimbra knows, by the id the config file names them with. Adding one (Codex,
//! Gemini CLI) is a file here and a line in `ALL`; nothing outside this folder changes.

mod claude_code;
mod codex;

use super::provider::Provider;

static CLAUDE_CODE: claude_code::ClaudeCode = claude_code::ClaudeCode;
static CODEX: codex::Codex = codex::Codex;

/// Every provider, in the order Settings lists them.
pub static ALL: &[&dyn Provider] = &[&CLAUDE_CODE, &CODEX];

pub fn by_id(id: &str) -> Option<&'static dyn Provider> {
    ALL.iter().copied().find(|provider| provider.id() == id)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_unique_and_found() {
        let ids: Vec<&str> = super::ALL.iter().map(|p| p.id()).collect();
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(ids.len(), unique.len());
        for id in ids {
            assert_eq!(super::by_id(id).map(|p| p.id()), Some(id));
        }
        assert!(super::by_id("nobody").is_none());
    }
}
