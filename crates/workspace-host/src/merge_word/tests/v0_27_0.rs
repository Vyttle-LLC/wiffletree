//! What v0.27.0, the first release with marks, reads and saves of them. `merge_word.rs` is its
//! file, unchanged, and the types here are copied from its `lib.rs`. Never bring them up to date.
#![allow(dead_code)]
use serde::{Deserialize, Serialize};
#[path = "v0_27_0/merge_word.rs"]
mod merge_word;
pub use merge_word::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attention {
    pub id: String,
    pub project_id: String,
    pub session_id: String,
    pub host: String,
    pub operation_id: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_request: Option<RepositoryRequest>,
    #[serde(default, skip_serializing_if = "QuestionRoute::is_direct")]
    pub route: QuestionRoute,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "with")]
pub enum QuestionRoute {
    #[default]
    Human,
    Parent {
        parent_id: String,
    },
    Escalated {
        parent_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
}
impl QuestionRoute {
    fn is_direct(&self) -> bool {
        *self == Self::Human
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    pub reason: String,
}
