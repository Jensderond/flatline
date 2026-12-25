//! What the advice needs to know about the project.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    /// The name of the DDEV project.
    pub name: String,
    pub framework: Framework,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Framework {
    Craft,
    Laravel,
    /// Any other project type of DDEV, such as `php` or `drupal11`.
    Other(String),
}

impl Framework {
    /// From DDEV's project type.
    pub fn from_ddev(project_type: &str) -> Self {
        match project_type {
            "craftcms" => Self::Craft,
            "laravel" => Self::Laravel,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Craft => "Craft",
            Self::Laravel => "Laravel",
            Self::Other(name) if name.is_empty() || name == "php" => "PHP",
            Self::Other(name) => name,
        }
    }
}
