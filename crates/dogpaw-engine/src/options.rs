use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    Spin,
    Check,
    Button,
    String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionDefinition {
    pub name: &'static str,
    pub kind: OptionKind,
    pub default_value: Option<String>,
    pub min: Option<i32>,
    pub max: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub hash_mb: usize,
    pub threads: usize,
    pub multi_pv: usize,
    pub move_overhead: Duration,
    pub ponder: bool,
    pub eval_file: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            hash_mb: 64,
            threads: 1,
            multi_pv: 1,
            move_overhead: Duration::from_millis(150),
            ponder: false,
            eval_file: String::new(),
        }
    }
}

impl Options {
    pub fn definitions() -> Vec<OptionDefinition> {
        let default = Self::default();
        vec![
            OptionDefinition {
                name: "Hash",
                kind: OptionKind::Spin,
                default_value: Some(default.hash_mb.to_string()),
                min: Some(1),
                max: Some(4096),
            },
            OptionDefinition {
                name: "Threads",
                kind: OptionKind::Spin,
                default_value: Some(default.threads.to_string()),
                min: Some(1),
                max: Some(
                    std::thread::available_parallelism()
                        .map(|v| v.get() as i32)
                        .unwrap_or(1),
                ),
            },
            OptionDefinition {
                name: "MultiPV",
                kind: OptionKind::Spin,
                default_value: Some(default.multi_pv.to_string()),
                min: Some(1),
                max: Some(16),
            },
            OptionDefinition {
                name: "Ponder",
                kind: OptionKind::Check,
                default_value: Some(default.ponder.to_string()),
                min: None,
                max: None,
            },
            OptionDefinition {
                name: "Move Overhead",
                kind: OptionKind::Spin,
                default_value: Some(default.move_overhead.as_millis().to_string()),
                min: Some(0),
                max: Some(5000),
            },
            OptionDefinition {
                name: "Clear Hash",
                kind: OptionKind::Button,
                default_value: None,
                min: None,
                max: None,
            },
            OptionDefinition {
                name: "Eval File",
                kind: OptionKind::String,
                default_value: Some("<empty>".to_string()),
                min: None,
                max: None,
            },
        ]
    }
}
