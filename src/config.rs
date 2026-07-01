//! Configuration module for LineFault v0.3.0.
//!
//! Loads user-configurable settings from `linefault.toml` in the workspace root.
//! Falls back to sensible defaults if the file doesn't exist.
//!
//! ## Configuration File Format
//!
//! ```toml
//! # linefault.toml
//! min_confidence = "MEDIUM"  # LOW, MEDIUM, HIGH, VERY_HIGH
//! ```

use crate::mir_usage::ConfidenceLevel;
use serde::Deserialize;
use std::path::Path;

/// User-facing configuration for LineFault analysis.
#[derive(Debug, Deserialize)]
pub struct LinefaultConfig {
    /// Minimum confidence level to emit LF200 warnings.
    /// Warnings below this threshold are suppressed.
    /// Default: "LOW" (show everything)
    #[serde(default = "default_min_confidence")]
    pub min_confidence: String,
    
    /// Maximum recursive depth when analyzing deeply nested structs.
    /// Default: 10
    #[serde(default = "default_max_nesting_depth")]
    pub max_nesting_depth: usize,
}

fn default_min_confidence() -> String {
    "LOW".to_string()
}

fn default_max_nesting_depth() -> usize {
    10
}

impl Default for LinefaultConfig {
    fn default() -> Self {
        Self {
            min_confidence: default_min_confidence(),
            max_nesting_depth: default_max_nesting_depth(),
        }
    }
}

impl LinefaultConfig {
    /// Parse min_confidence string into ConfidenceLevel enum.
    pub fn min_confidence_level(&self) -> ConfidenceLevel {
        match self.min_confidence.to_uppercase().as_str() {
            "MEDIUM" => ConfidenceLevel::Medium,
            "HIGH" => ConfidenceLevel::High,
            "VERY_HIGH" => ConfidenceLevel::VeryHigh,
            _ => ConfidenceLevel::Low, // default: show all
        }
    }

    /// Load configuration from `linefault.toml` in the given directory.
    /// Returns default config if file doesn't exist or parsing fails.
    pub fn load_from_dir(dir: &Path) -> Self {
        let config_path = dir.join("linefault.toml");
        if !config_path.exists() {
            return Self::default();
        }

        match std::fs::read_to_string(&config_path) {
            Ok(content) => {
                match toml::from_str::<LinefaultConfig>(&content) {
                    Ok(config) => config,
                    Err(_) => Self::default(),
                }
            }
            Err(_) => Self::default(),
        }
    }

    /// Load configuration by searching for linefault.toml relative to the
    /// current working directory (typically the workspace/crate root).
    pub fn load() -> Self {
        if let Ok(cwd) = std::env::current_dir() {
            // Walk up from the current dir looking for a linefault.toml.
            // v0.4.6 (I7): decision is based on FILE EXISTENCE, not on whether
            // min_confidence differs from its default. Pehle wale code mein agar
            // file `min_confidence = "LOW"` (=default) set karti thi, to use "not
            // found" maan liya jaata tha aur uska max_nesting_depth miss ho jaata.
            let mut dir = cwd.as_path();
            loop {
                if dir.join("linefault.toml").exists() {
                    return Self::load_from_dir(dir);
                }
                // Cargo.toml = workspace/crate root — yahi tak walk-up karo.
                if dir.join("Cargo.toml").exists() {
                    break;
                }
                match dir.parent() {
                    Some(parent) => dir = parent,
                    None => break,
                }
            }
        }
        Self::default()
    }
}
