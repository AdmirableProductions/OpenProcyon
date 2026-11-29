//! Not-retail look-profile flags shared by systems that cannot import `render`.
use bevy::prelude::*;

/// Not retail: extras from the active look profile that combat and other systems can read.
///
/// Absent when no look is loaded (unit tests, the classic renderer). Then every option is off
/// and the compare master is treated as on.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct LookExtras {
    /// `nets.mast` from the profile: drape an energy net over a mast, redirecting from a destroyed sail.
    pub mast_nets: bool,
    /// The look's compare master is on. `true` when the profile has no compare object.
    pub master: bool,
}

impl Default for LookExtras {
    fn default() -> Self {
        Self { mast_nets: false, master: true }
    }
}

impl LookExtras {
    /// Mast-grouped nets are on only when the profile asks for them and the compare master is on.
    pub fn use_mast_nets(&self) -> bool {
        self.mast_nets && self.master
    }
}

#[cfg(test)]
mod tests {
    use super::LookExtras;

    #[test]
    fn mast_nets_need_the_profile_flag_and_the_master() {
        assert!(!LookExtras { mast_nets: true, master: false }.use_mast_nets());
        assert!(!LookExtras { mast_nets: false, master: true }.use_mast_nets());
        assert!(LookExtras { mast_nets: true, master: true }.use_mast_nets());
        assert!(!LookExtras::default().use_mast_nets());
    }
}
