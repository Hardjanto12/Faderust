//! Pure evaluator for per-app auto-routing rules and scene auto-switch triggers.
//!
//! Has no Win32 dependencies so matching, priority, wildcard globs, and scene
//! fallback logic are unit-tested on every platform.

use std::collections::HashMap;

use faderust_engine::apps::AppAudio;

use crate::config::{Config, InputEntry, Preset, RoutingRule, RuleMatch, SceneTrigger};

/// A program matched to a virtual group strip (`group:<id>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedApp {
    pub exe: String,
    pub name: String,
    pub pids: Vec<u32>,
}

/// Output of evaluating all enabled [`RoutingRule`] entries against running apps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoutingPlan {
    /// Group device id (lowercase, e.g. `group:voice`) -> matched programs.
    pub groups: HashMap<String, Vec<MatchedApp>>,
    /// All PIDs belonging to matched programs (candidates for auto-parking).
    pub park_pids: Vec<u32>,
}

/// Case-insensitive wildcard match supporting `*`.
/// If `pattern` contains no `*`, checks case-insensitive substring containment.
pub fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let pat = pattern.trim().to_ascii_lowercase();
    let txt = text.to_ascii_lowercase();
    if pat.is_empty() {
        return false;
    }
    if !pat.contains('*') {
        return txt.contains(&pat);
    }
    let parts: Vec<&str> = pat.split('*').collect();
    let mut pos = 0usize;
    let first = parts[0];
    if !first.is_empty() {
        if !txt.starts_with(first) {
            return false;
        }
        pos = first.len();
    }
    for part in &parts[1..parts.len() - 1] {
        if part.is_empty() {
            continue;
        }
        match txt[pos..].find(part) {
            Some(found) => pos += found + part.len(),
            None => return false,
        }
    }
    let last = parts[parts.len() - 1];
    if !last.is_empty() {
        return txt[pos..].ends_with(last);
    }
    true
}

/// Checks whether a single `rule` matches `app`.
pub fn rule_matches(rule: &RoutingRule, app: &AppAudio, active_game_exe: Option<&str>) -> bool {
    if !rule.enabled {
        return false;
    }
    match &rule.matcher {
        RuleMatch::Exe(target) => {
            let t = target.trim();
            !t.is_empty() && app.exe.eq_ignore_ascii_case(t)
        }
        RuleMatch::Pattern(pat) => {
            wildcard_matches(pat, &app.exe)
                || app.path.as_deref().is_some_and(|p| wildcard_matches(pat, p))
        }
        RuleMatch::ActiveGame => {
            active_game_exe.is_some_and(|g| app.exe.eq_ignore_ascii_case(g))
        }
    }
}

/// Evaluates `rules` against currently playing `apps`.
///
/// - Any app already captured manually via an explicit `app:<exe>` input is skipped
///   to avoid double-capturing it.
/// - First matching enabled rule wins per app.
/// - Group keys are normalized to lowercase `group:<id>`.
pub fn evaluate_rules(
    rules: &[RoutingRule],
    apps: &[AppAudio],
    active_game_exe: Option<&str>,
    explicit_app_inputs: &[String],
) -> RoutingPlan {
    let mut plan = RoutingPlan::default();
    for app in apps {
        let is_explicit = explicit_app_inputs
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&app.exe));
        if is_explicit {
            continue;
        }
        let Some(rule) = rules
            .iter()
            .find(|r| rule_matches(r, app, active_game_exe))
        else {
            continue;
        };
        let target = normalize_group_device(&rule.target_group);
        plan.groups.entry(target).or_default().push(MatchedApp {
            exe: app.exe.clone(),
            name: app.name.clone(),
            pids: app.pids.clone(),
        });
        for &pid in &app.pids {
            if !plan.park_pids.contains(&pid) {
                plan.park_pids.push(pid);
            }
        }
    }
    plan
}

/// Normalizes a group id to lowercase `group:<slug>`.
pub fn normalize_group_device(id: &str) -> String {
    let slug = id
        .trim()
        .strip_prefix("group:")
        .or_else(|| id.trim().strip_prefix("GROUP:"))
        .unwrap_or(id.trim())
        .to_ascii_lowercase();
    format!("group:{slug}")
}

/// Evaluates scene auto-switch triggers.
///
/// Returns `Some(scene_name)` for the first preset with a matching trigger, or
/// `default_scene` if no trigger is active.
pub fn evaluate_scene_trigger(
    presets: &[Preset],
    apps: &[AppAudio],
    active_game_exe: Option<&str>,
    default_scene: Option<&str>,
) -> Option<String> {
    for preset in presets {
        if preset.auto_triggers.is_empty() {
            continue;
        }
        let matched = preset.auto_triggers.iter().any(|t| match t {
            SceneTrigger::ActiveGame => active_game_exe.is_some(),
            SceneTrigger::Exe(exe) => {
                let target = exe.trim();
                !target.is_empty() && apps.iter().any(|a| a.exe.eq_ignore_ascii_case(target))
            }
        });
        if matched {
            return Some(preset.name.clone());
        }
    }
    default_scene
        .filter(|name| presets.iter().any(|p| p.name == *name))
        .map(str::to_string)
}

/// Ensures starter category strips (`Voice`, `Music`, `Game`) and default rules exist.
/// Idempotent: never duplicates existing strips or rules.
pub fn apply_starter_setup(config: &mut Config) -> bool {
    let mut changed = false;
    for (label, device) in [
        ("Voice", "group:voice"),
        ("Music", "group:music"),
        ("Game", "group:game"),
    ] {
        if !config
            .inputs
            .iter()
            .any(|i| i.device.eq_ignore_ascii_case(device))
        {
            config.inputs.push(InputEntry {
                label: label.into(),
                device: device.into(),
                fx: Default::default(),
                duck: Default::default(),
                muted: false,
            });
            changed = true;
        }
    }

    let starter_rules = [
        ("voice-discord", RuleMatch::Exe("discord.exe".into()), "group:voice"),
        ("voice-teams", RuleMatch::Exe("ms-teams.exe".into()), "group:voice"),
        ("music-spotify", RuleMatch::Exe("spotify.exe".into()), "group:music"),
        ("game-active", RuleMatch::ActiveGame, "group:game"),
    ];
    for (id, matcher, target) in starter_rules {
        if !config.routing_rules.iter().any(|r| r.id == id) {
            config.routing_rules.push(RoutingRule {
                id: id.into(),
                enabled: true,
                matcher,
                target_group: target.into(),
            });
            changed = true;
        }
    }
    if changed {
        *config = config.clone().normalized();
    }
    changed
}

/// Extracts a concise single-line summary for a group strip's active apps.
pub fn format_group_apps(names: &[String]) -> String {
    match names {
        [] => "Waiting…".into(),
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} +{}", rest.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Gain;

    fn app(exe: &str, path: Option<&str>, pids: Vec<u32>) -> AppAudio {
        AppAudio {
            exe: exe.into(),
            path: path.map(Into::into),
            name: exe.trim_end_matches(".exe").into(),
            pids,
            device: None,
            volume: 1.0,
            muted: false,
        }
    }

    fn rule(id: &str, matcher: RuleMatch, target: &str) -> RoutingRule {
        RoutingRule {
            id: id.into(),
            enabled: true,
            matcher,
            target_group: target.into(),
        }
    }

    fn preset(name: &str, triggers: Vec<SceneTrigger>) -> Preset {
        Preset {
            name: name.into(),
            gains: vec![vec![Gain::default()]],
            input_mutes: vec![],
            output_masters: vec![],
            include_fx: true,
            input_fx: vec![],
            output_fx: vec![],
            auto_triggers: triggers,
        }
    }

    #[test]
    fn wildcard_glob_and_substring_matching() {
        assert!(wildcard_matches(
            "*steamapps*",
            r"D:\SteamLibrary\steamapps\common\CS2\cs2.exe"
        ));
        assert!(wildcard_matches("valorant*", "VALORANT-Win64-Shipping.exe"));
        assert!(wildcard_matches("discord", "Discord.exe"));
        assert!(!wildcard_matches("*.mp3", "spotify.exe"));
        assert!(!wildcard_matches("", "spotify.exe"));
    }

    #[test]
    fn evaluate_rules_priority_and_explicit_exclusion() {
        let rules = vec![
            rule("r1", RuleMatch::Exe("discord.exe".into()), "group:voice"),
            rule("r2", RuleMatch::Pattern("*steamapps*".into()), "group:game"),
            rule("r3", RuleMatch::ActiveGame, "group:game"),
            rule("r4", RuleMatch::Exe("spotify.exe".into()), "group:music"),
        ];
        let apps = vec![
            app("Discord.exe", None, vec![10, 11]),
            app(
                "cs2.exe",
                Some(r"D:\Steam\steamapps\common\cs2\cs2.exe"),
                vec![20],
            ),
            app("spotify.exe", None, vec![30]),
            app("custom_game.exe", None, vec![40]),
        ];
        let explicit = vec!["spotify.exe".to_string()];
        let plan = evaluate_rules(&rules, &apps, Some("custom_game.exe"), &explicit);

        assert_eq!(plan.groups["group:voice"].len(), 1);
        assert_eq!(plan.groups["group:game"].len(), 2);
        assert!(!plan.groups.contains_key("group:music"));
        assert_eq!(plan.park_pids, vec![10, 11, 20, 40]);
    }

    #[test]
    fn scene_trigger_switches_and_falls_back_to_default() {
        let presets = vec![
            preset("Default", vec![]),
            preset("Streaming", vec![SceneTrigger::Exe("obs64.exe".into())]),
            preset("Gaming", vec![SceneTrigger::ActiveGame]),
        ];
        let obs = vec![app("obs64.exe", None, vec![5])];
        assert_eq!(
            evaluate_scene_trigger(&presets, &obs, None, Some("Default")).as_deref(),
            Some("Streaming")
        );
        assert_eq!(
            evaluate_scene_trigger(&presets, &[], Some("cs2.exe"), Some("Default")).as_deref(),
            Some("Gaming")
        );
        assert_eq!(
            evaluate_scene_trigger(&presets, &[], None, Some("Default")).as_deref(),
            Some("Default")
        );
    }

    #[test]
    fn starter_setup_is_idempotent() {
        let mut cfg = Config::default();
        assert!(apply_starter_setup(&mut cfg));
        assert_eq!(cfg.inputs.len(), 3);
        assert_eq!(cfg.routing_rules.len(), 4);
        assert!(!apply_starter_setup(&mut cfg));
        assert_eq!(cfg.inputs.len(), 3);
        assert_eq!(cfg.routing_rules.len(), 4);
    }

    #[test]
    fn formats_group_strip_subtitle() {
        assert_eq!(format_group_apps(&[]), "Waiting…");
        assert_eq!(format_group_apps(&["Discord".into()]), "Discord");
        assert_eq!(
            format_group_apps(&["CS2".into(), "VALORANT".into()]),
            "CS2 +1"
        );
    }
}
