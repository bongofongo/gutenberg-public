//! Renders a clap command tree as Markdown: the command reference in docs/ is generated with this,
//! so it cannot drift from what the programs accept.
use clap::Command;

pub fn markdown(cmd: &Command, title: &str, intro: &str) -> String {
    let mut out = format!("# {title}\n\n{intro}\n\n");
    out.push_str("| Command | What it does |\n|---|---|\n");
    let mut rows = Vec::new();
    collect(cmd, cmd.get_name(), &mut rows);
    for (path, c) in &rows {
        out.push_str(&format!("| [`{path}`](#{}) | {} |\n", anchor(path), c.get_about().map(|a| a.to_string()).unwrap_or_default()));
    }
    if cmd.get_arguments().any(|a| a.is_global_set()) {
        out.push_str("\n## Options that work everywhere\n\n");
        args_table(cmd, &mut out, true);
    }
    for (path, c) in &rows {
        out.push_str(&format!("\n## `{path}`\n\n"));
        let about = c.get_long_about().or(c.get_about()).map(|a| a.to_string()).unwrap_or_default();
        if !about.is_empty() { out.push_str(&about); out.push_str("\n\n"); }
        let usage = (*c).clone().bin_name(path.clone()).render_usage().to_string();
        out.push_str(&format!("```\n{}\n```\n\n", usage.trim_start_matches("Usage: ").trim()));
        args_table(c, &mut out, false);
        if let Some(h) = c.get_after_long_help().or(c.get_after_help()) { out.push_str(&format!("{h}\n")); }
    }
    out
}

fn anchor(path: &str) -> String { path.replace(' ', "-") }

fn collect<'a>(cmd: &'a Command, path: &str, rows: &mut Vec<(String, &'a Command)>) {
    for c in cmd.get_subcommands().filter(|c| !c.is_hide_set() && c.get_name() != "help") {
        let p = format!("{path} {}", c.get_name());
        if c.get_subcommands().any(|s| !s.is_hide_set() && s.get_name() != "help") {
            if c.get_arguments().any(|a| !a.is_global_set() && !a.is_hide_set()) { rows.push((p.clone(), c)); }
            collect(c, &p, rows);
        } else {
            rows.push((p, c));
        }
    }
}

fn args_table(c: &Command, out: &mut String, global: bool) {
    let args: Vec<_> = c.get_arguments().filter(|a| !a.is_hide_set() && a.is_global_set() == global && a.get_id() != "help" && a.get_id() != "version").collect();
    if args.is_empty() { return; }
    out.push_str("| Argument | Meaning |\n|---|---|\n");
    for a in args {
        let value = a.get_value_names().map(|v| v.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(" ")).unwrap_or_default();
        let takes = a.get_num_args().map(|n| n.max_values() > 0).unwrap_or(true) && !matches!(a.get_action(), clap::ArgAction::SetTrue | clap::ArgAction::SetFalse | clap::ArgAction::Count);
        let name = match (a.get_long(), a.get_short()) {
            (Some(l), Some(s)) => format!("`-{s}`, `--{l}{}`", if takes { format!(" {value}") } else { String::new() }),
            (Some(l), None) => format!("`--{l}{}`", if takes { format!(" {value}") } else { String::new() }),
            (None, Some(s)) => format!("`-{s}`"),
            (None, None) => format!("`{}{}`", value, if a.get_num_args().map(|n| n.max_values() > 1).unwrap_or(false) { "..." } else { "" }),
        };
        let mut help = a.get_long_help().or(a.get_help()).map(|h| h.to_string()).unwrap_or_default().replace('\n', " ");
        let choices: Vec<String> = a.get_possible_values().iter().filter(|p| !p.is_hide_set()).map(|p| format!("`{}`", p.get_name())).collect();
        if !choices.is_empty() && !takes_bool(a) { help.push_str(&format!(" One of {}.", choices.join(", "))); }
        out.push_str(&format!("| {name} | {} |\n", help.replace('|', "\\|")));
    }
    out.push('\n');
}
fn takes_bool(a: &clap::Arg) -> bool { matches!(a.get_action(), clap::ArgAction::SetTrue | clap::ArgAction::SetFalse) }
