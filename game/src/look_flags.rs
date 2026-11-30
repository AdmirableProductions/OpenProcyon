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
    /// Not retail: `black_holes.consume_wrecks` from the profile: draw destroyed hulls into a hole.
    pub consume_wrecks: bool,
    /// Not retail: `black_holes.consume_shots` from the profile: pull shells into a hole and destroy them at the horizon.
    pub consume_shots: bool,
    /// Not retail: live-ship kill radius as a share of the pull radius. `None` uses retail `Pull::core()`.
    pub kill: Option<f32>,
    /// Not retail: `black_holes.drop`, how far under the ship plane the hole and disc sit, a share of the pull radius.
    pub drop: f32,
    /// The `black_holes` compare group is on. `true` when the profile has no compare object.
    pub black_holes: bool,
    /// The look's compare master is on. `true` when the profile has no compare object.
    pub master: bool,
}

impl Default for LookExtras {
    fn default() -> Self {
        Self { mast_nets: false, consume_wrecks: false, consume_shots: false, kill: None, drop: 0.0, black_holes: true, master: true }
    }
}

impl LookExtras {
    /// Mast-grouped nets are on only when the profile asks for them and the compare master is on.
    pub fn use_mast_nets(&self) -> bool {
        self.mast_nets && self.master
    }

    /// Wrecks are drawn into a hole only when the profile asks for it, the compare master is on, and the `black_holes` group is on.
    pub fn use_consume_wrecks(&self) -> bool {
        self.consume_wrecks && self.master && self.black_holes
    }

    /// Shells are pulled into a hole only when the profile asks for it, the compare master is on, and the `black_holes` group is on.
    pub fn use_consume_shots(&self) -> bool {
        self.consume_shots && self.master && self.black_holes
    }

    /// The live-ship kill share when the option is on and the compare flags allow it.
    pub fn kill_share(&self) -> Option<f32> {
        (self.master && self.black_holes).then_some(self.kill).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::LookExtras;

    #[test]
    fn mast_nets_need_the_profile_flag_and_the_master() {
        assert!(!LookExtras { mast_nets: true, master: false, ..Default::default() }.use_mast_nets());
        assert!(!LookExtras { mast_nets: false, master: true, ..Default::default() }.use_mast_nets());
        assert!(LookExtras { mast_nets: true, master: true, ..Default::default() }.use_mast_nets());
        assert!(!LookExtras::default().use_mast_nets());
    }

    #[test]
    fn consume_wrecks_need_the_profile_flag_the_master_and_the_black_holes_group() {
        let on = LookExtras { consume_wrecks: true, master: true, black_holes: true, ..Default::default() };
        assert!(on.use_consume_wrecks());
        assert!(!LookExtras { consume_wrecks: true, master: false, black_holes: true, ..Default::default() }.use_consume_wrecks());
        assert!(!LookExtras { consume_wrecks: true, master: true, black_holes: false, ..Default::default() }.use_consume_wrecks());
        assert!(!LookExtras { consume_wrecks: false, master: true, black_holes: true, ..Default::default() }.use_consume_wrecks());
        assert!(!LookExtras::default().use_consume_wrecks());
    }

    #[test]
    fn consume_shots_and_kill_need_the_profile_flag_the_master_and_the_black_holes_group() {
        let on = LookExtras { consume_shots: true, kill: Some(0.125), master: true, black_holes: true, ..Default::default() };
        assert!(on.use_consume_shots());
        assert_eq!(on.kill_share(), Some(0.125));
        assert!(!LookExtras { consume_shots: true, master: false, black_holes: true, ..Default::default() }.use_consume_shots());
        assert!(LookExtras { consume_shots: true, master: false, black_holes: true, kill: Some(0.125), ..Default::default() }.kill_share().is_none());
        assert!(LookExtras { kill: Some(0.125), master: true, black_holes: false, ..Default::default() }.kill_share().is_none());
        assert!(LookExtras::default().kill_share().is_none());
        assert!(!LookExtras::default().use_consume_shots());
    }
}
