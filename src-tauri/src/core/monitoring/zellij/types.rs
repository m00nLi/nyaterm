use serde::Serialize;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct ZellijOverview {
    pub available: bool,
    pub version: String,
    pub sessions: Vec<ZellijSession>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ZellijSession {
    pub name: String,
    pub created: String,
    pub status: String,
    pub running: bool,
}
