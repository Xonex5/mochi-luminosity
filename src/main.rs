//! Screen luminosity: each screen's luminosity and gamma, set apart.
//!
//! The plugin keeps the levels, in `$XDG_STATE_HOME/mochi/gamma.json`, and
//! offers the control center card and the actions. Mochi's night light
//! applies them, with its `screen` action: the compositor takes one gamma
//! table a screen from one program, and on Hyprland a second program asking
//! for a screen's gamma blocks that screen for everyone until Hyprland
//! restarts. So night light stays the only one that asks, and puts its
//! warmth and each screen's level in one table.
//!
//! Night light forgets the levels when it stops: the plugin sends every
//! screen's level again each time night light, or the plugin, starts.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mochi_sdk::{CallError, ModuleCommand, ModuleCtx, ModuleEvent, Value, json};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

/// How long after a change the levels are saved: a slider's drag writes
/// the file at most once in that time.
const SAVE_EVERY: Duration = Duration::from_secs(2);
/// The gamma a screen can take, as night light's `screen` does.
const GAMMA_MIN: f64 = 0.5;
const GAMMA_MAX: f64 = 5.0;
/// Night light's `screen` takes no less luminosity than this, in percent.
const LUMINOSITY_FLOOR: u32 = 5;
/// The problem when night light has no `screen` action: no Mochi release
/// has it yet.
const NO_SCREEN_ACTION: &str =
    "This Mochi's night light has no screen action: see the plugin's README";

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    /// How much `up` and `down` change the luminosity, in percent.
    step: u32,
    /// The lowest luminosity, in percent.
    min_luminosity: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            step: 5,
            min_luminosity: 20,
        }
    }
}

/// One screen's levels, as saved.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Level {
    /// Percent, from `min_luminosity` to 100.
    luminosity: u32,
    gamma: f64,
}

impl Default for Level {
    fn default() -> Self {
        Self {
            luminosity: 100,
            gamma: 1.0,
        }
    }
}

impl Level {
    fn is_normal(&self) -> bool {
        *self == Self::default()
    }

    /// Where the gamma sits on the card's slider, from 0 to 1. The slider is
    /// logarithmic, so each step on it changes the gamma by the same ratio.
    fn gamma_position(&self) -> f64 {
        let position = (self.gamma / GAMMA_MIN).ln() / (GAMMA_MAX / GAMMA_MIN).ln();
        (position * 10_000.0).round() / 10_000.0
    }

    /// Night light's `screen` arguments after the output.
    fn args(&self) -> [String; 2] {
        [
            format!("{:.2}", f64::from(self.luminosity) / 100.0),
            format!("{:.2}", self.gamma),
        ]
    }
}

/// Night light, from its published state.
#[derive(Debug, Clone, Default, PartialEq)]
struct Nightlight {
    /// It can set the gamma.
    available: bool,
    /// The temperature on the screens now, when warm.
    warmth: Option<u64>,
    problem: Option<String>,
    /// Screens whose gamma the compositor refused it.
    refused: Vec<String>,
}

impl Nightlight {
    fn read(state: &Value) -> Self {
        let current = state["current"].as_u64().unwrap_or(6500);
        Self {
            available: state["available"].as_bool().unwrap_or(false),
            warmth: (current < 6500).then_some(current),
            problem: state["problem"].as_str().map(str::to_owned),
            refused: state["refused"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect(),
        }
    }
}

struct Screens {
    settings: Settings,
    /// By connector name; only screens that aren't normal.
    levels: BTreeMap<String, Level>,
    /// `None` while night light isn't running.
    nightlight: Option<Nightlight>,
    /// Why the levels can't be applied, from the last call to night light.
    problem: Option<String>,
    /// Each call's result: a success clears `problem`, a failure sets it.
    results: mpsc::UnboundedSender<Result<(), String>>,
    /// When to save the levels, which changed since they were saved; `None`
    /// when there is nothing to save, so no timer runs.
    save_at: Option<Instant>,
}

fn main() -> std::process::ExitCode {
    mochi_sdk::run(run)
}

async fn run(mut ctx: ModuleCtx) -> Result<(), mochi_sdk::Error> {
    let settings: Settings = ctx.settings()?;
    let (results, mut answered) = mpsc::unbounded_channel();
    let mut screens = Screens {
        levels: load(settings.min_luminosity.max(LUMINOSITY_FLOOR)),
        settings,
        nightlight: None,
        problem: None,
        results,
        save_at: None,
    };
    screens.publish(&ctx);

    let mut outputs = ctx.compositor_changes();
    let mut listed = screen_list(&ctx);
    loop {
        tokio::select! {
            event = ctx.next_event() => match event {
                None => break,
                Some(ModuleEvent::Command(command)) => screens.command(&ctx, command),
                Some(ModuleEvent::State { module, state }) if module == "nightlight" => {
                    screens.nightlight_changed(&ctx, &state);
                }
                Some(_) => {}
            },
            Some(result) = answered.recv() => screens.answered(&ctx, result),
            // Workspaces change far more often than screens.
            Ok(()) = outputs.changed() => {
                let now = screen_list(&ctx);
                if now != listed {
                    listed = now;
                    screens.publish(&ctx);
                }
            }
            () = sleep_until(screens.save_at.unwrap_or_else(Instant::now)),
                if screens.save_at.is_some() => screens.save(),
        }
    }
    screens.save();
    Ok(())
}

impl Screens {
    fn nightlight_changed(&mut self, ctx: &ModuleCtx, state: &Value) {
        let now = (!state.is_null()).then(|| Nightlight::read(state));
        let was_ready = self.nightlight.as_ref().is_some_and(|n| n.available);
        let ready = now.as_ref().is_some_and(|n| n.available);
        if now == self.nightlight {
            return;
        }
        self.nightlight = now;
        // Night light started, got the gamma back, or this plugin started
        // again. Every screen goes to it, normal ones too: a level set
        // before the plugin crashed may still be in night light while the
        // saved file says normal.
        if ready && !was_ready {
            self.problem = None;
            let mut names = known(ctx);
            names.extend(self.levels.keys().cloned());
            for name in names {
                self.send(ctx, &name);
            }
        }
        self.publish(ctx);
    }

    /// Night light answered a `screen` call: the problem goes with the
    /// first success, and is logged once when it changes.
    fn answered(&mut self, ctx: &ModuleCtx, result: Result<(), String>) {
        let problem = result.err();
        if problem == self.problem {
            return;
        }
        if let Some(problem) = &problem {
            eprintln!("{problem}");
        }
        self.problem = problem;
        self.publish(ctx);
    }

    fn command(&mut self, ctx: &ModuleCtx, command: ModuleCommand) {
        let action = command.action.clone();
        let result = match action.as_str() {
            "luminosity" => {
                let text = command.args.str("level").unwrap_or_default().to_owned();
                self.change(ctx, command.args.str("screen"), |level, min, _| {
                    let value = relative(&text, f64::from(level.luminosity))
                        .ok_or_else(|| format!("{text:?} isn't a level: give 80, +10 or -10"))?;
                    level.luminosity = (value.round() as i64).clamp(i64::from(min), 100) as u32;
                    Ok(())
                })
            }
            "gamma" => {
                let text = command.args.str("value").unwrap_or_default().to_owned();
                self.change(ctx, command.args.str("screen"), |level, _, _| {
                    let value = relative(&text, level.gamma)
                        .ok_or_else(|| format!("{text:?} isn't a gamma: give 1.2, +0.1 or -0.1"))?;
                    level.gamma = (value.clamp(GAMMA_MIN, GAMMA_MAX) * 100.0).round() / 100.0;
                    Ok(())
                })
            }
            // The card's gamma slider: a view's expressions have no
            // logarithm, so the card sends where the slider is.
            "gamma-position" => {
                let position = command.args.float("position").unwrap_or_default();
                self.change(ctx, command.args.str("screen"), |level, _, _| {
                    level.gamma = gamma_at(position)?;
                    Ok(())
                })
            }
            "up" | "down" => {
                let sign: i64 = if action == "up" { 1 } else { -1 };
                self.change(ctx, command.args.str("screen"), |level, min, step| {
                    let value = i64::from(level.luminosity) + sign * i64::from(step);
                    level.luminosity = value.clamp(i64::from(min), 100) as u32;
                    Ok(())
                })
            }
            "reset" => self.change(ctx, command.args.str("screen"), |level, _, _| {
                *level = Level::default();
                Ok(())
            }),
            "status" => return command.answer(Ok(self.status(ctx))),
            other => Err(format!("gamma has no action {other}")),
        };
        command.reply(result);
    }

    /// Changes the screens `target` names with `change`, and sends them to
    /// night light.
    fn change(
        &mut self,
        ctx: &ModuleCtx,
        target: Option<&str>,
        change: impl FnMut(&mut Level, u32, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        let names = self.targets(ctx, target)?;
        let to_send = self.set(names, change)?;
        if to_send.is_empty() {
            return Ok(());
        }
        self.save_at
            .get_or_insert_with(|| Instant::now() + SAVE_EVERY);
        for name in &to_send {
            self.send(ctx, name);
        }
        self.publish(ctx);
        Ok(())
    }

    /// Changes the levels of the screens in `names`, and says which ones to
    /// send to night light: those that changed. A slider sends its place on
    /// every pointer move, and many moves round to the level the screen
    /// already has. While night light can't apply the levels, it's all of
    /// them: picking the same level again is another try.
    fn set(
        &mut self,
        names: Vec<String>,
        mut change: impl FnMut(&mut Level, u32, u32) -> Result<(), String>,
    ) -> Result<Vec<String>, String> {
        let min = self.settings.min_luminosity.max(LUMINOSITY_FLOOR);
        let retry = self.problem.is_some();
        let mut to_send = Vec::new();
        for name in names {
            let before = self.levels.get(&name).copied().unwrap_or_default();
            let mut level = before;
            change(&mut level, min, self.settings.step)?;
            if level.is_normal() {
                self.levels.remove(&name);
            } else {
                self.levels.insert(name.clone(), level);
            }
            if level != before || retry {
                to_send.push(name);
            }
        }
        Ok(to_send)
    }

    /// Hands one screen's level to night light.
    fn send(&self, ctx: &ModuleCtx, name: &str) {
        if !self.nightlight.as_ref().is_some_and(|n| n.available) {
            // Sent when night light is back.
            return;
        }
        let [luminosity, gamma] = self.levels.get(name).copied().unwrap_or_default().args();
        let call = ctx.call("nightlight", "screen", &[name, &luminosity, &gamma]);
        let results = self.results.clone();
        tokio::spawn(async move {
            let result = call.await.map_err(problem);
            let _ = results.send(result);
        });
    }

    /// The screens an action's `screen` names: one by its connector,
    /// `focused`, the default, or `all`.
    fn targets(&self, ctx: &ModuleCtx, target: Option<&str>) -> Result<Vec<String>, String> {
        let known = known(ctx);
        match target.unwrap_or("focused") {
            "all" => Ok(known.into_iter().collect()),
            "focused" => ctx
                .compositor()
                .focused_output
                .map(|name| vec![name])
                .ok_or_else(|| "the compositor doesn't say which screen is focused".to_owned()),
            name if known.contains(name) => Ok(vec![name.to_owned()]),
            name => Err(format!(
                "no screen named {name}; the screens are {}",
                known.into_iter().collect::<Vec<_>>().join(", ")
            )),
        }
    }

    fn payload(&self, ctx: &ModuleCtx) -> Value {
        let nightlight = self.nightlight.as_ref();
        let screens: Vec<Value> = screen_list(ctx)
            .into_iter()
            .map(|(name, label)| {
                let level = self.levels.get(&name).copied().unwrap_or_default();
                let refused = nightlight.is_some_and(|n| n.refused.contains(&name));
                screen_state(&name, &label, level, refused)
            })
            .collect();
        let problem = self.problem.clone().or_else(|| match nightlight {
            None => Some("Screen luminosity needs the nightlight module".to_owned()),
            Some(nightlight) => nightlight.problem.clone(),
        });
        json!({
            "available": nightlight.is_some_and(|n| n.available),
            "problem": problem,
            "warmth": nightlight.and_then(|n| n.warmth),
            "min": self.settings.min_luminosity.max(LUMINOSITY_FLOOR),
            "by_name": by_name(&screens),
            "screens": screens,
        })
    }

    fn publish(&self, ctx: &ModuleCtx) {
        ctx.publish_state(self.payload(ctx));
    }

    fn status(&self, ctx: &ModuleCtx) -> String {
        let mut lines: Vec<String> = known(ctx)
            .into_iter()
            .map(|name| {
                let level = self.levels.get(&name).copied().unwrap_or_default();
                let refused = self
                    .nightlight
                    .as_ref()
                    .is_some_and(|n| n.refused.contains(&name));
                let note = if refused {
                    ", but the compositor refuses its gamma"
                } else {
                    ""
                };
                format!(
                    "{name}: luminosity {}%, gamma {:.2}{note}",
                    level.luminosity, level.gamma
                )
            })
            .collect();
        if let Some(problem) = self.payload(ctx)["problem"].as_str() {
            lines.push(problem.to_owned());
        }
        lines.join("\n")
    }

    fn save(&mut self) {
        if self.save_at.take().is_none() {
            return;
        }
        let path = state_file();
        let text = serde_json::to_string_pretty(&self.levels).unwrap_or_default();
        if let Err(error) = write_atomically(&path, &(text + "\n")) {
            eprintln!("cannot save the levels to {}: {error}", path.display());
        }
    }
}

/// One screen, as the card reads it.
fn screen_state(name: &str, label: &str, level: Level, refused: bool) -> Value {
    json!({
        "name": name,
        "label": label,
        "luminosity": level.luminosity,
        "gamma": level.gamma,
        "gamma_text": format!("{:.2}", level.gamma),
        "gamma_position": level.gamma_position(),
        "adjusted": !level.is_normal(),
        "refused": refused,
    })
}

/// The screens by name: the card finds the one picked there, since a view's
/// expressions can't search a list.
fn by_name(screens: &[Value]) -> Value {
    screens
        .iter()
        .filter_map(|screen| Some((screen["name"].as_str()?.to_owned(), screen.clone())))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// The gamma at a place on the card's slider, the reverse of
/// [`Level::gamma_position`], to two decimals.
fn gamma_at(position: f64) -> Result<f64, String> {
    if !position.is_finite() {
        return Err(format!(
            "{position} isn't a place on the slider: give 0 to 1"
        ));
    }
    let gamma = GAMMA_MIN * (GAMMA_MAX / GAMMA_MIN).powf(position.clamp(0.0, 1.0));
    Ok((gamma * 100.0).round() / 100.0)
}

/// What the card and `status` say when night light refused a level.
fn problem(error: CallError) -> String {
    match error {
        CallError::NotEnabled(_) => {
            "Screen luminosity needs the nightlight module: add it to `modules`".to_owned()
        }
        CallError::UnknownAction { .. } => NO_SCREEN_ACTION.to_owned(),
        error => format!("night light can't set a screen's level: {error}"),
    }
}

/// The compositor's screens with their descriptions, leaving out Mochi's
/// own virtual ones, which have no gamma.
fn screen_list(ctx: &ModuleCtx) -> Vec<(String, String)> {
    ctx.compositor()
        .outputs
        .into_iter()
        .filter(|output| !output.name.starts_with("MOCHI-"))
        .map(|output| (output.name, output.description))
        .collect()
}

fn known(ctx: &ModuleCtx) -> BTreeSet<String> {
    screen_list(ctx).into_iter().map(|(name, _)| name).collect()
}

/// `80` is 80, `+10` and `-10` move `current` by 10. A trailing `%` is fine.
fn relative(text: &str, current: f64) -> Option<f64> {
    let text = text.trim().trim_end_matches('%');
    let (sign, number) = match text.as_bytes().first()? {
        b'+' => (1.0, &text[1..]),
        b'-' => (-1.0, &text[1..]),
        _ => return text.parse::<f64>().ok().filter(|value| value.is_finite()),
    };
    let delta: f64 = number
        .parse()
        .ok()
        .filter(|value: &f64| value.is_finite())?;
    Some(current + sign * delta)
}

/// Writes `text` to a file beside `path`, then renames it over `path`: a
/// crash mid-write leaves the old file whole, never a truncated one.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let written = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

fn state_file() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")
        });
    base.join("mochi/gamma.json")
}

/// The saved levels, kept in range; none when the file is missing or broken.
fn load(min_luminosity: u32) -> BTreeMap<String, Level> {
    let path = state_file();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return BTreeMap::new();
    };
    let levels: BTreeMap<String, Level> = match serde_json::from_str(&text) {
        Ok(levels) => levels,
        Err(error) => {
            eprintln!("ignoring {}: {error}", path.display());
            return BTreeMap::new();
        }
    };
    levels
        .into_iter()
        .map(|(name, level)| {
            let level = Level {
                luminosity: level.luminosity.clamp(min_luminosity, 100),
                gamma: level.gamma.clamp(GAMMA_MIN, GAMMA_MAX),
            };
            (name, level)
        })
        .filter(|(_, level)| !level.is_normal())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_absolute_or_relative() {
        assert_eq!(relative("80", 50.0), Some(80.0));
        assert_eq!(relative("+10", 50.0), Some(60.0));
        assert_eq!(relative("-10%", 50.0), Some(40.0));
        assert_eq!(relative("1.2", 1.0), Some(1.2));
        assert_eq!(relative("+0.1", 1.0), Some(1.1));
        assert_eq!(relative("bright", 1.0), None);
        assert_eq!(relative("+", 1.0), None);
        assert_eq!(relative("", 1.0), None);
    }

    #[test]
    fn levels_go_to_night_light_as_fractions() {
        let level = Level {
            luminosity: 60,
            gamma: 1.3,
        };
        assert_eq!(level.args(), ["0.60".to_owned(), "1.30".to_owned()]);
        assert_eq!(
            Level::default().args(),
            ["1.00".to_owned(), "1.00".to_owned()]
        );
    }

    #[test]
    fn the_gamma_slider_is_logarithmic() {
        let at = |gamma| {
            Level {
                luminosity: 100,
                gamma,
            }
            .gamma_position()
        };
        assert_eq!(at(GAMMA_MIN), 0.0);
        assert_eq!(at(GAMMA_MAX), 1.0);
        // Doubling the gamma is the same distance everywhere.
        assert!((at(1.0) - at(0.5) - (at(4.0) - at(2.0))).abs() < 0.001);
        assert_eq!(gamma_at(0.0), Ok(0.5));
        assert_eq!(gamma_at(1.0), Ok(5.0));
        assert_eq!(gamma_at(1.7), Ok(5.0));
        assert_eq!(gamma_at(-3.0), Ok(0.5));
        assert!(gamma_at(f64::NAN).is_err());
    }

    #[test]
    fn a_gamma_comes_back_from_its_place_on_the_slider() {
        for hundredths in 50..=500 {
            let gamma = f64::from(hundredths) / 100.0;
            let level = Level {
                luminosity: 100,
                gamma,
            };
            assert_eq!(gamma_at(level.gamma_position()), Ok(gamma));
        }
    }

    #[test]
    fn the_card_finds_a_screen_by_name() {
        let warm = Level {
            luminosity: 80,
            gamma: 1.2,
        };
        let screens = [
            screen_state("DP-2", "Dell", warm, false),
            screen_state("HDMI-A-1", "TV", Level::default(), true),
        ];
        let by_name = by_name(&screens);
        assert_eq!(by_name["DP-2"]["gamma_text"], "1.20");
        assert_eq!(by_name["DP-2"]["gamma_position"], 0.3802);
        assert_eq!(by_name["DP-2"]["adjusted"], true);
        assert_eq!(by_name["HDMI-A-1"]["gamma_text"], "1.00");
        assert_eq!(by_name["HDMI-A-1"]["refused"], true);
        assert!(by_name["eDP-1"].is_null());
    }

    #[test]
    fn only_screens_that_changed_go_to_night_light() {
        let (results, _answered) = mpsc::unbounded_channel();
        let mut screens = Screens {
            settings: Settings::default(),
            levels: BTreeMap::new(),
            nightlight: None,
            problem: None,
            results,
            save_at: None,
        };
        let names = || vec!["DP-2".to_owned(), "HDMI-A-1".to_owned()];
        let one = || vec!["DP-2".to_owned()];
        let drag = |screens: &mut Screens, names, position| {
            screens.set(names, |level, _, _| {
                level.gamma = gamma_at(position)?;
                Ok(())
            })
        };
        assert_eq!(drag(&mut screens, one(), 0.5), Ok(one()));
        assert_eq!(screens.levels["DP-2"].gamma, 1.58);
        // The next pointer move rounds to the same gamma.
        assert_eq!(drag(&mut screens, one(), 0.5001), Ok(vec![]));
        assert_eq!(
            drag(&mut screens, names(), 0.5),
            Ok(vec!["HDMI-A-1".to_owned()])
        );
        assert!(drag(&mut screens, one(), f64::NAN).is_err());
        assert_eq!(screens.levels["DP-2"].gamma, 1.58);
        // Night light failed: the same place again is another try.
        screens.problem = Some(NO_SCREEN_ACTION.to_owned());
        assert_eq!(drag(&mut screens, names(), 0.5), Ok(names()));
    }

    #[test]
    fn a_mochi_without_the_screen_action_says_so() {
        let missing = CallError::UnknownAction {
            module: "nightlight".into(),
            action: "screen".into(),
        };
        assert_eq!(problem(missing), NO_SCREEN_ACTION);
        assert!(problem(CallError::NotEnabled("nightlight".into())).contains("`modules`"));
        assert_eq!(
            problem(CallError::Failed("no such screen".into())),
            "night light can't set a screen's level: no such screen"
        );
    }

    #[test]
    fn saving_replaces_the_file_whole() {
        let dir = std::env::temp_dir().join(format!("gamma-save-{}", std::process::id()));
        let path = dir.join("mochi/gamma.json");
        write_atomically(&path, "{\"DP-2\": 1}\n").unwrap();
        write_atomically(&path, "{}\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}\n");
        assert!(!dir.join("mochi/gamma.json.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nightlight_reads_its_state() {
        let warm = Nightlight::read(&json!({
            "available": true,
            "current": 3500,
            "problem": null,
        }));
        assert!(warm.available);
        assert_eq!(warm.warmth, Some(3500));
        let off = Nightlight::read(&json!({
            "available": true,
            "current": 6500,
            "refused": ["DP-2"],
        }));
        assert_eq!(off.warmth, None);
        assert_eq!(off.refused, ["DP-2"]);
    }
}
