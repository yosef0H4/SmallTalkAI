//! The buttons of the controllers. Only those this program needs are read, so the game keeps
//! all others: one can walk around with the keyboard open. SteamVR lets the user choose other ones.
use crate::openvr::{ActiveSet, Device, OpenVr};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use smalltalkai::config::AppConfig;

const KEYS: &str = "/actions/keyboard";
const PRESS: &str = "/actions/keyboard/in/press";
const GRAB: &str = "/actions/keyboard/in/grab";
const BUZZ: &str = "/actions/keyboard/out/buzz";
/// Apart from the others, as the game should not lose the stick.
const CARRY: &str = "/actions/carry";
const STICK: &str = "/actions/carry/in/distance";
const HANDS: [&str; 2] = ["/user/hand/left", "/user/hand/right"];
/// Each controller, and what moves its pointer.
const CONTROLLERS: [(&str, &str, &str); 6] = [
    ("oculus_touch", "joystick", "joystick"),
    ("knuckles", "thumbstick", "joystick"),
    ("vive_controller", "trackpad", "trackpad"),
    ("holographic_controller", "joystick", "joystick"),
    ("hpmotioncontroller", "joystick", "joystick"),
    ("generic", "trackpad", "trackpad"),
];
/// Keeps the trigger from the game while a key is pointed at, for users whose SteamVR allows that.
const FIRST: i32 = 0x0100_0000;

/// What SteamVR wants to know: the actions, and the buttons for them on each controller.
fn files() -> Vec<(String, Value)> {
    let file = |controller: &str| format!("{controller}.json");
    let bindings = CONTROLLERS.map(|(c, ..)| json!({"controller_type": c, "binding_url": file(c)}));
    let actions = json!({
        "actions": [
            {"name": PRESS, "type": "boolean", "requirement": "mandatory"},
            {"name": GRAB, "type": "boolean", "requirement": "suggested"},
            {"name": STICK, "type": "vector2", "requirement": "optional"},
            {"name": BUZZ, "type": "vibration", "requirement": "optional"},
        ],
        "action_sets": [
            {"name": KEYS, "usage": "leftright"},
            {"name": CARRY, "usage": "leftright"},
        ],
        "default_bindings": bindings,
        "localization": [{
            "language_tag": "en_US",
            KEYS: "SmallTalkAI",
            CARRY: "While carrying",
            PRESS: "Press a key",
            GRAB: "Move and turn",
            STICK: "Nearer or farther",
            BUZZ: "Vibration",
        }],
    });
    let mut all = vec![("actions.json".into(), actions)];
    all.extend(CONTROLLERS.map(|(controller, stick, mode)| {
        let button = |hand: &str, name: &str, action: &str| {
            json!({
                "path": format!("{hand}/input/{name}"),
                "mode": "button",
                "inputs": {"click": {"output": action}},
            })
        };
        let sources: Vec<Value> = HANDS
            .iter()
            .flat_map(|hand| [button(hand, "trigger", PRESS), button(hand, "grip", GRAB)])
            .collect();
        let sticks = HANDS.map(|hand| {
            json!({
                "path": format!("{hand}/input/{stick}"),
                "mode": mode,
                "inputs": {"position": {"output": STICK}},
            })
        });
        let haptics =
            HANDS.map(|hand| json!({"path": format!("{hand}/output/haptic"), "output": BUZZ}));
        let binding = json!({
            "name": "SmallTalkAI",
            "description": "",
            "controller_type": controller,
            "bindings": {
                KEYS: {"sources": sources, "haptics": haptics},
                CARRY: {"sources": sticks},
            },
        });
        (file(controller), binding)
    }));
    all
}

/// What one hand does. Nothing where SteamVR does not tell.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pressed {
    pub trigger: Option<bool>,
    pub grip: Option<bool>,
    /// Away from the user is positive.
    pub stick: f32,
}

pub struct Controls {
    keys: u64,
    carry: u64,
    press: u64,
    grab: u64,
    stick: u64,
    buzz: u64,
    hands: [u64; 2],
    /// SteamVR refuses to put this before the game.
    refused: bool,
}
impl Controls {
    pub fn new(vr: &OpenVr) -> Result<Self> {
        let folder = AppConfig::state_dir().join("vr-buttons");
        std::fs::create_dir_all(&folder)?;
        for (name, content) in files() {
            let (file, text) = (folder.join(name), serde_json::to_string_pretty(&content)?);
            if std::fs::read_to_string(&file).ok().as_ref() != Some(&text) {
                std::fs::write(&file, text)?;
            }
        }
        let actions = folder.join("actions.json");
        vr.set_actions(actions.to_str().context("the folder's name")?)?;
        Ok(Self {
            keys: vr.action_set(KEYS)?,
            carry: vr.action_set(CARRY)?,
            press: vr.action(PRESS)?,
            grab: vr.action(GRAB)?,
            stick: vr.action(STICK)?,
            buzz: vr.action(BUZZ)?,
            hands: [vr.input_source(HANDS[0])?, vr.input_source(HANDS[1])?],
            refused: false,
        })
    }
    /// `aimed` are the hands whose trigger is meant for a key.
    pub fn read(&mut self, vr: &OpenVr, aimed: [bool; 2]) -> [Pressed; 2] {
        let first = !self.refused && aimed != [false; 2];
        if !self.update(vr, if first { aimed } else { [false; 2] }) {
            if !first {
                return Default::default();
            }
            self.refused = true;
            if !self.update(vr, [false; 2]) {
                return Default::default();
            }
        }
        self.hands.map(|hand| Pressed {
            trigger: vr.is_pressed(self.press, hand),
            grip: vr.is_pressed(self.grab, hand),
            stick: vr.stick(self.stick, hand).map_or(0.0, |(_, up)| up),
        })
    }
    fn update(&self, vr: &OpenVr, first: [bool; 2]) -> bool {
        let keys = |side: usize| ActiveSet {
            set: self.keys,
            device: self.hands[side],
            priority: if first[side] { FIRST } else { 0 },
            ..Default::default()
        };
        let carry = ActiveSet {
            set: self.carry,
            ..Default::default()
        };
        vr.update_actions(&[keys(0), keys(1), carry])
    }
    pub fn buzz(&self, vr: &OpenVr, side: usize, strong: bool) {
        let (seconds, strength) = if strong { (0.012, 0.7) } else { (0.004, 0.18) };
        vr.vibrate(self.buzz, self.hands[side], seconds, strength);
    }
}

/// SteamVR's own laser takes the grip button for itself, and tells it as the middle one of a mouse.
#[derive(Default)]
pub struct Middle(Vec<Device>);
impl Middle {
    pub fn set(&mut self, device: Device, down: bool) {
        self.0.retain(|known| *known != device);
        if down {
            self.0.push(device);
        }
    }
    pub fn has(&self, device: Device) -> bool {
        self.0.contains(&device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_controller_can_press_and_grab_with_both_hands_and_leaves_the_game_the_rest() {
        let files = files();
        let of = |name: &str| &files.iter().find(|file| file.0 == name).unwrap().1;
        for binding in of("actions.json")["default_bindings"].as_array().unwrap() {
            let file = of(binding["binding_url"].as_str().unwrap());
            assert_eq!(file["controller_type"], binding["controller_type"]);
            let sources = file["bindings"][KEYS]["sources"].as_array().unwrap();
            let paths: Vec<_> = sources
                .iter()
                .map(|s| s["path"].as_str().unwrap())
                .collect();
            assert_eq!(paths.len(), 4);
            assert!(paths
                .iter()
                .all(|p| p.ends_with("/trigger") || p.ends_with("/grip")));
        }
    }
}
