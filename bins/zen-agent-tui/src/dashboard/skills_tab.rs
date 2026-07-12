use super::{DashboardState, DashboardTab, DashboardTabPanel};

#[derive(Debug, Default)]
pub struct SkillsTab;

impl SkillsTab {
    pub fn new() -> Self {
        Self
    }
}

impl DashboardTabPanel for SkillsTab {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tab(&self) -> DashboardTab {
        DashboardTab::Skills
    }

    fn draw_lines(&self, _state: &DashboardState) -> Vec<String> {
        vec!["Skills".to_owned(), "Loading skill catalog...".to_owned()]
    }
}
