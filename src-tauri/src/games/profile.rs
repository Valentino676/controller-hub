use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameProfile {
    pub id: String,
    pub display_name: String,
    pub executable_names: Vec<String>,
    pub preferred_strategy: String,
    pub deadzone_left: f32,
    pub deadzone_right: f32,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl GameProfile {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.id.trim().is_empty() || self.display_name.trim().is_empty() {
            return Err("Profile ID and display name are required");
        }
        if !(0.0..=0.95).contains(&self.deadzone_left)
            || !(0.0..=0.95).contains(&self.deadzone_right)
        {
            return Err("Deadzone must be between 0.0 and 0.95");
        }
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use super::GameProfile;

    fn sample() -> GameProfile {
        GameProfile {
            id: "gta-v".into(),
            display_name: "Grand Theft Auto V".into(),
            executable_names: vec!["GTA5.exe".into(), "GTA5_Enhanced.exe".into()],
            preferred_strategy: "native_first".into(),
            deadzone_left: 0.08,
            deadzone_right: 0.08,
            invert_x: false,
            invert_y: false,
        }
    }

    #[test]
    fn accepts_reasonable_profile() {
        assert!(sample().validate().is_ok());
    }

    #[test]
    fn rejects_empty_identity() {
        let mut profile = sample();
        profile.display_name.clear();
        assert!(profile.validate().is_err());
    }

    #[test]
    fn rejects_out_of_range_deadzone() {
        let mut profile = sample();
        profile.deadzone_left = 1.0;
        assert!(profile.validate().is_err());
    }
}


pub fn default_profiles() -> Vec<GameProfile> {
    vec![
        GameProfile {
            id: "gta-v".into(),
            display_name: "Grand Theft Auto V / FiveM".into(),
            executable_names: vec!["GTA5.exe".into(), "GTA5_Enhanced.exe".into(), "FiveM.exe".into(), "FiveM_bXXXX_GTAProcess.exe".into()],
            preferred_strategy: "native_first".into(),
            deadzone_left: 0.08, deadzone_right: 0.08,
            invert_x: false, invert_y: false,
        },
        GameProfile {
            id: "steam".into(),
            display_name: "Steam-Spiele (Standard)".into(),
            executable_names: vec!["steam.exe".into()],
            preferred_strategy: "native_first".into(),
            deadzone_left: 0.06, deadzone_right: 0.06,
            invert_x: false, invert_y: false,
        },
    ]
}
