use anyhow::{Context, Result};
use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use itertools::Itertools;
#[allow(clippy::wildcard_imports)]
use ratatui::{prelude::*, widgets::*};
use std::{
    cell::RefCell,
    cmp::{max, min},
    io,
    rc::Rc,
};
use style::palette::tailwind;
use tui_input::Input;
use tui_input::backend::crossterm::EventHandler;
use unicode_width::UnicodeWidthStr;

use crate::{
    searchable::Searchable,
    ssh,
    ssh_config::editor::{self, FieldEdit, HostEdits, NewHost},
};

const INFO_TEXT: &str =
    "(Esc) quit | (↑/↓) move | (enter) connect | (a) add | (e) edit | (r) reload";

#[derive(Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct AppConfig {
    pub config_paths: Vec<String>,

    pub search_filter: Option<String>,
    pub sort_by_name: bool,
    pub sort_by_levenshtein: bool,
    pub show_proxy_command: bool,

    pub command_template: Option<String>,
    pub use_source_config: bool,
    pub write_config_paths: Vec<String>,
    pub command_template_on_session_start: Option<String>,
    pub command_template_on_session_end: Option<String>,
    pub exit_after_ssh_session_ends: bool,
}

pub struct App {
    config: AppConfig,

    search: Input,

    table_state: TableState,
    hosts: Searchable<ssh::Host>,
    table_columns_constraints: Vec<Constraint>,

    palette: tailwind::Palette,
}

#[derive(PartialEq)]
enum AppKeyAction {
    Ok,
    Stop,
    Continue,
}

impl App {
    /// # Errors
    ///
    /// Will return `Err` if the SSH configuration file cannot be parsed.
    pub fn new(config: &AppConfig) -> Result<App> {
        let mut hosts = Vec::new();

        for path in &config.config_paths {
            let parsed_hosts = match ssh::parse_config(path) {
                Ok(hosts) => hosts,
                Err(err) => {
                    if let ssh::ParseConfigError::Io(io_err) = &err
                        && io_err.kind() == std::io::ErrorKind::NotFound
                    {
                        if path == "/etc/ssh/ssh_config" || config.write_config_paths.contains(path)
                        {
                            // Missing default/editable files may be created
                            // through the add-host flow.
                            continue;
                        }

                        anyhow::bail!(
                            "SSH configuration file not found: {path}\nCreate it, or pass a different path with -c/--config."
                        );
                    }

                    anyhow::bail!("Failed to parse SSH configuration file: {err:?}");
                }
            };

            hosts.extend(parsed_hosts);
        }

        if config.sort_by_name {
            hosts.sort_by_key(|host| host.name.to_lowercase());
        }

        let search_input = config.search_filter.clone().unwrap_or_default();
        let matcher = SkimMatcherV2::default();

        let mut app = App {
            config: config.clone(),

            search: search_input.clone().into(),

            table_state: TableState::default().with_selected(0),
            table_columns_constraints: Vec::new(),
            palette: tailwind::BLUE,

            hosts: Searchable::new(
                config.sort_by_levenshtein,
                hosts,
                &search_input,
                move |host: &&ssh::Host, search_value: &str| -> bool {
                    search_value.is_empty()
                        || matcher.fuzzy_match(&host.name, search_value).is_some()
                        || matcher
                            .fuzzy_match(&host.destination, search_value)
                            .is_some()
                        || matcher.fuzzy_match(&host.aliases, search_value).is_some()
                },
            ),
        };
        app.calculate_table_columns_constraints();

        Ok(app)
    }

    /// # Errors
    ///
    /// Will return `Err` if the terminal cannot be configured.
    pub fn start(&mut self) -> Result<()> {
        let stdout = io::stdout().lock();
        let backend = CrosstermBackend::new(stdout);
        let terminal = Rc::new(RefCell::new(Terminal::new(backend)?));
        let mut restore_guard = TerminalRestoreGuard::new(&terminal);

        setup_terminal(&terminal)?;
        let run_result = self.run(&terminal);
        let restore_result = restore_terminal(&terminal);
        if restore_result.is_ok() {
            restore_guard.disarm();
        }

        run_result?;
        restore_result
    }

    fn run<B>(&mut self, terminal: &Rc<RefCell<Terminal<B>>>) -> Result<()>
    where
        B: Backend + std::io::Write,
        <B as Backend>::Error: Send + Sync + 'static,
    {
        loop {
            terminal.borrow_mut().draw(|f| ui(f, self))?;

            let ev = event::read()?;

            if let Event::Key(key) = ev {
                if key.kind == KeyEventKind::Press {
                    let action = self.on_key_press(terminal, key)?;
                    match action {
                        AppKeyAction::Ok => continue,
                        AppKeyAction::Stop => break,
                        AppKeyAction::Continue => {}
                    }
                }

                self.handle_search_event(&ev);
            }
        }

        Ok(())
    }

    fn on_key_press<B>(
        &mut self,
        terminal: &Rc<RefCell<Terminal<B>>>,
        key: KeyEvent,
    ) -> Result<AppKeyAction>
    where
        B: Backend + std::io::Write,
        <B as Backend>::Error: Send + Sync + 'static,
    {
        #[allow(clippy::enum_glob_use)]
        use KeyCode::*;

        let is_ctrl_pressed = key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl_pressed {
            let action = self.on_key_press_ctrl(key);
            if action != AppKeyAction::Continue {
                return Ok(action);
            }
        }

        match key.code {
            Esc => return Ok(AppKeyAction::Stop),
            Down => self.next(),
            Up => self.previous(),
            Home => self.table_state.select(Some(0)),
            End => self
                .table_state
                .select(Some(self.hosts.len().saturating_sub(1))),
            PageDown => {
                let i = self.table_state.selected().unwrap_or(0);
                let target = min(i.saturating_add(21), self.hosts.len().saturating_sub(1));

                self.table_state.select(Some(target));
            }
            PageUp => {
                let i = self.table_state.selected().unwrap_or(0);
                let target = max(i.saturating_sub(21), 0);

                self.table_state.select(Some(target));
            }
            Enter => {
                let selected = self.table_state.selected().unwrap_or(0);
                if selected >= self.hosts.len() {
                    return Ok(AppKeyAction::Ok);
                }

                let host = self.hosts[selected].clone();

                restore_terminal(terminal)?;
                let command_result = self.run_selected_host(&host);
                let setup_result = setup_terminal(terminal);
                setup_result?;
                command_result?;

                if self.config.exit_after_ssh_session_ends {
                    return Ok(AppKeyAction::Stop);
                }
            }
            Char('a') if !is_ctrl_pressed => {
                let action_result = self.add_host_interactive(terminal);
                show_action_error(terminal, &action_result)?;
                if action_result.is_err() {
                    return Ok(AppKeyAction::Ok);
                }
            }
            Char('e') if !is_ctrl_pressed => {
                let action_result = self.edit_selected_host_interactive(terminal);
                show_action_error(terminal, &action_result)?;
                if action_result.is_err() {
                    return Ok(AppKeyAction::Ok);
                }
            }
            Char('r') if !is_ctrl_pressed => self.reload_hosts()?,
            _ => return Ok(AppKeyAction::Continue),
        }

        Ok(AppKeyAction::Ok)
    }

    fn run_selected_host(&self, host: &ssh::Host) -> Result<()> {
        if let Some(template) = &self.config.command_template_on_session_start {
            host.run_command_template(template)?;
        }

        let session_result = match &self.config.command_template {
            Some(template) => host.run_command_template(template),
            None => host.run_ssh(self.config.use_source_config),
        };

        // Session-end hooks should still run when the SSH command returns a
        // non-zero status.
        let end_result = match &self.config.command_template_on_session_end {
            Some(template) => host.run_command_template(template),
            None => Ok(()),
        };

        session_result?;
        end_result
    }

    fn add_host_interactive<B>(&mut self, terminal: &Rc<RefCell<Terminal<B>>>) -> Result<()>
    where
        B: Backend + std::io::Write,
        <B as Backend>::Error: Send + Sync + 'static,
    {
        let Some(path) = choose_write_path(terminal, &self.config.write_config_paths)? else {
            return Ok(());
        };
        let Some(alias) = prompt_required(terminal, "Host alias (blank cancels)")? else {
            return Ok(());
        };
        let host = NewHost {
            alias,
            hostname: prompt_optional(terminal, "HostName")?,
            user: prompt_optional(terminal, "User")?,
            port: prompt_optional(terminal, "Port")?,
            proxy_jump: prompt_optional(terminal, "ProxyJump (jump host)")?,
            proxy_command: prompt_optional(
                terminal,
                "ProxyCommand (advanced; OpenSSH runs this through a shell)",
            )?,
        };
        editor::append_host(&editor::resolve_path(&path), &host)?;
        self.reload_hosts()
    }

    fn edit_selected_host_interactive<B>(
        &mut self,
        terminal: &Rc<RefCell<Terminal<B>>>,
    ) -> Result<()>
    where
        B: Backend + std::io::Write,
        <B as Backend>::Error: Send + Sync + 'static,
    {
        let selected = self.table_state.selected().unwrap_or(0);
        let host = self
            .hosts
            .iter()
            .nth(selected)
            .cloned()
            .context("no host is selected")?;
        if host.origins.is_empty() {
            anyhow::bail!("the selected host has no editable source declaration");
        }

        let edit_heading = format!("Editing Host {} (blank keeps, '-' removes)", host.name);
        let mut edits = HostEdits {
            hostname: prompt_edit(
                terminal,
                &format!("{edit_heading}\n\nHostName"),
                Some(&host.destination),
            )?,
            user: prompt_edit(
                terminal,
                &format!("{edit_heading}\n\nUser"),
                host.user.as_deref(),
            )?,
            port: prompt_edit(
                terminal,
                &format!("{edit_heading}\n\nPort"),
                host.port.as_deref(),
            )?,
            proxy_jump: prompt_edit(
                terminal,
                &format!("{edit_heading}\n\nProxyJump"),
                host.proxy_jump.as_deref(),
            )?,
            proxy_command: prompt_edit(
                terminal,
                &format!("{edit_heading}\n\nProxyCommand"),
                host.proxy_command.as_deref(),
            )?,
        };
        if matches!(edits.proxy_jump, FieldEdit::Set(_))
            && host.proxy_command.is_some()
            && matches!(edits.proxy_command, FieldEdit::Keep)
        {
            edits.proxy_command = FieldEdit::Remove;
        }
        if matches!(edits.proxy_command, FieldEdit::Set(_))
            && host.proxy_jump.is_some()
            && matches!(edits.proxy_jump, FieldEdit::Keep)
        {
            edits.proxy_jump = FieldEdit::Remove;
        }

        let mut origins = host.origins;
        origins.sort_by(|left, right| {
            left.path()
                .cmp(right.path())
                .then_with(|| right.line().cmp(&left.line()))
        });
        origins.dedup();
        for origin in &origins {
            editor::update_host(origin, &edits)?;
        }
        self.reload_hosts()
    }

    fn reload_hosts(&mut self) -> Result<()> {
        let mut config = self.config.clone();
        config.search_filter = Some(self.search.value().to_string());
        let reloaded = App::new(&config)?;
        self.hosts = reloaded.hosts;
        self.table_columns_constraints = reloaded.table_columns_constraints;
        self.table_state
            .select((!self.hosts.is_empty()).then_some(0));
        Ok(())
    }

    fn on_key_press_ctrl(&mut self, key: KeyEvent) -> AppKeyAction {
        #[allow(clippy::enum_glob_use)]
        use KeyCode::*;

        match key.code {
            Char('c') => AppKeyAction::Stop,
            Char('j' | 'n') => {
                self.next();
                AppKeyAction::Ok
            }
            Char('k' | 'p') => {
                self.previous();
                AppKeyAction::Ok
            }
            _ => AppKeyAction::Continue,
        }
    }

    /// Updates the search input from a terminal event, re-filters the host
    /// list, and keeps the table selection valid.
    ///
    /// When the search text actually changes, the selection resets to the
    /// top result instead of keeping its previous numeric index: the old
    /// index could otherwise point at an unrelated host in the newly
    /// filtered list, making an apparently-unmatched host look selected.
    fn handle_search_event(&mut self, ev: &Event) {
        let search_value_before = self.search.value().to_string();
        self.search.handle_event(ev);

        if self.search.value() == search_value_before {
            let selected = self.table_state.selected().unwrap_or(0);
            if selected >= self.hosts.len() {
                self.table_state.select(Some(match self.hosts.len() {
                    0 => 0,
                    _ => self.hosts.len() - 1,
                }));
            }
        } else {
            self.hosts.search(self.search.value());
            self.table_state.select(Some(0));
        }
    }

    fn next(&mut self) {
        let i = match self.table_state.selected() {
            Some(i) => {
                if self.hosts.is_empty() || i >= self.hosts.len() - 1 {
                    0
                } else {
                    i + 1
                }
            }
            None => 0,
        };
        self.table_state.select(Some(i));
    }

    fn previous(&mut self) {
        let i = match self.table_state.selected() {
            Some(i) => {
                if self.hosts.is_empty() {
                    0
                } else if i == 0 {
                    self.hosts.len() - 1
                } else {
                    i - 1
                }
            }
            None => 0,
        };
        self.table_state.select(Some(i));
    }

    fn calculate_table_columns_constraints(&mut self) {
        let mut lengths = Vec::new();

        let name_len = self
            .hosts
            .iter()
            .map(|d| d.name.as_str())
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or(0);
        lengths.push(name_len);

        let aliases_len = self
            .hosts
            .non_filtered_iter()
            .map(|d| d.aliases.as_str())
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or(0);
        lengths.push(aliases_len);

        let user_len = self
            .hosts
            .non_filtered_iter()
            .map(|d| match &d.user {
                Some(user) => user.as_str(),
                None => "",
            })
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or(0);
        lengths.push(user_len);

        let destination_len = self
            .hosts
            .non_filtered_iter()
            .map(|d| d.destination.as_str())
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or(0);
        lengths.push(destination_len);

        let port_len = self
            .hosts
            .non_filtered_iter()
            .map(|d| match &d.port {
                Some(port) => port.as_str(),
                None => "",
            })
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or(0);
        lengths.push(port_len);

        if self.config.show_proxy_command {
            let proxy_len = self
                .hosts
                .non_filtered_iter()
                .map(ssh::Host::proxy_display)
                .map(|proxy| UnicodeWidthStr::width(proxy.as_str()))
                .max()
                .unwrap_or(0);
            lengths.push(proxy_len);
        }

        let mut new_constraints = vec![
            // +1 for padding
            Constraint::Length(u16::try_from(lengths[0]).unwrap_or_default() + 1),
        ];
        new_constraints.extend(
            lengths
                .iter()
                .skip(1)
                .map(|len| Constraint::Min(u16::try_from(*len).unwrap_or_default() + 1)),
        );
        self.table_columns_constraints = new_constraints;
    }
}

#[derive(Debug, Eq, PartialEq)]
enum PromptKeyAction {
    Continue,
    Submit,
    Cancel,
}

fn handle_prompt_key(value: &mut String, key: KeyEvent) -> PromptKeyAction {
    if key.kind != KeyEventKind::Press {
        return PromptKeyAction::Continue;
    }

    match key.code {
        KeyCode::Enter => PromptKeyAction::Submit,
        KeyCode::Esc => PromptKeyAction::Cancel,
        KeyCode::Backspace => {
            value.pop();
            PromptKeyAction::Continue
        }
        KeyCode::Char('c' | 'z') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            PromptKeyAction::Cancel
        }
        KeyCode::Char(character)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            value.push(character);
            PromptKeyAction::Continue
        }
        _ => PromptKeyAction::Continue,
    }
}

fn append_prompt_paste(value: &mut String, pasted: &str) {
    value.extend(pasted.chars().filter(|character| !character.is_control()));
}

fn render_prompt(frame: &mut Frame, prompt: &str, value: &str) {
    let area = frame.area();
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(format!(
            "{prompt}: {value}\n\nEnter submits | Esc/Ctrl+C cancels | Backspace edits"
        ))
        .block(Block::bordered().title(" SSH host editor "))
        .wrap(Wrap { trim: false }),
        area,
    );
}

fn read_terminal_line<B>(terminal: &Rc<RefCell<Terminal<B>>>, prompt: &str) -> Result<String>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    let mut value = String::new();

    loop {
        terminal
            .borrow_mut()
            .draw(|frame| render_prompt(frame, prompt, &value))?;

        match event::read()? {
            Event::Key(key) => match handle_prompt_key(&mut value, key) {
                PromptKeyAction::Continue => {}
                PromptKeyAction::Submit => return Ok(value.trim().to_string()),
                PromptKeyAction::Cancel => return Ok(String::new()),
            },
            Event::Paste(pasted) => append_prompt_paste(&mut value, &pasted),
            _ => {}
        }
    }
}

fn prompt_required<B>(terminal: &Rc<RefCell<Terminal<B>>>, prompt: &str) -> Result<Option<String>>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    let value = read_terminal_line(terminal, prompt)?;
    Ok((!value.is_empty()).then_some(value))
}

fn prompt_optional<B>(terminal: &Rc<RefCell<Terminal<B>>>, prompt: &str) -> Result<Option<String>>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    prompt_required(terminal, prompt)
}

fn prompt_edit<B>(
    terminal: &Rc<RefCell<Terminal<B>>>,
    name: &str,
    current: Option<&str>,
) -> Result<FieldEdit>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    let prompt = current.map_or_else(|| name.to_string(), |value| format!("{name} [{value}]"));
    match read_terminal_line(terminal, &prompt)?.as_str() {
        "" => Ok(FieldEdit::Keep),
        "-" => Ok(FieldEdit::Remove),
        value => Ok(FieldEdit::Set(value.to_string())),
    }
}

fn choose_write_path<B>(
    terminal: &Rc<RefCell<Terminal<B>>>,
    paths: &[String],
) -> Result<Option<String>>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    match paths {
        [] => anyhow::bail!("no writable SSH configuration path is configured"),
        [path] => Ok(Some(path.clone())),
        _ => {
            let choices = paths
                .iter()
                .enumerate()
                .map(|(index, path)| format!("  {}. {path}", index + 1))
                .join("\n");
            let prompt = format!(
                "Choose the SSH config to update:\n{choices}\n\nConfig number (blank cancels)"
            );
            let selection = read_terminal_line(terminal, &prompt)?;
            if selection.is_empty() {
                return Ok(None);
            }
            let index: usize = selection
                .parse()
                .context("config selection must be a number")?;
            paths
                .get(index.saturating_sub(1))
                .cloned()
                .map(Some)
                .context("config selection is out of range")
        }
    }
}

fn show_action_error<B>(
    terminal: &Rc<RefCell<Terminal<B>>>,
    action_result: &Result<()>,
) -> Result<()>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    if let Err(error) = action_result {
        let _ = read_terminal_line(
            terminal,
            &format!("Error: {error:#}\n\nPress Enter to return"),
        )?;
    }
    Ok(())
}

struct TerminalRestoreGuard<'a, B>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    terminal: &'a Rc<RefCell<Terminal<B>>>,
    armed: bool,
}

impl<'a, B> TerminalRestoreGuard<'a, B>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    fn new(terminal: &'a Rc<RefCell<Terminal<B>>>) -> Self {
        Self {
            terminal,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl<B> Drop for TerminalRestoreGuard<'_, B>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    fn drop(&mut self) {
        if self.armed {
            let _ = restore_terminal(self.terminal);
        }
    }
}

fn setup_terminal<B>(terminal: &Rc<RefCell<Terminal<B>>>) -> Result<()>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    let mut terminal = terminal.borrow_mut();

    // setup terminal
    enable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        Hide,
        EnterAlternateScreen,
        EnableMouseCapture
    )?;

    Ok(())
}

fn restore_terminal<B>(terminal: &Rc<RefCell<Terminal<B>>>) -> Result<()>
where
    B: Backend + std::io::Write,
    <B as Backend>::Error: Send + Sync + 'static,
{
    let mut terminal = terminal.borrow_mut();
    terminal.clear()?;

    // restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        Show,
        LeaveAlternateScreen,
        DisableMouseCapture,
    )?;

    Ok(())
}

fn ui(f: &mut Frame, app: &mut App) {
    let rects = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(5),
        Constraint::Length(3),
    ])
    .split(f.area());

    render_searchbar(f, app, rects[0]);

    render_table(f, app, rects[1]);

    render_footer(f, app, rects[2]);

    let mut cursor_position = rects[0].as_position();
    cursor_position.x += u16::try_from(app.search.cursor()).unwrap_or_default() + 4;
    cursor_position.y += 1;

    f.set_cursor_position(cursor_position);
}

fn render_searchbar(f: &mut Frame, app: &mut App, area: Rect) {
    let info_footer = Paragraph::new(Line::from(app.search.value())).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::new().fg(app.palette.c400))
            .border_type(BorderType::Rounded)
            .padding(Padding::horizontal(3)),
    );
    f.render_widget(info_footer, area);
}

fn render_table(f: &mut Frame, app: &mut App, area: Rect) {
    let header_style = Style::default().fg(tailwind::CYAN.c500);
    let selected_style = Style::default().add_modifier(Modifier::REVERSED);

    let mut header_names = vec!["Name", "Aliases", "User", "Destination", "Port"];
    if app.config.show_proxy_command {
        header_names.push("Proxy");
    }

    let header = header_names
        .iter()
        .copied()
        .map(Cell::from)
        .collect::<Row>()
        .style(header_style)
        .height(1);

    let rows = app.hosts.iter().map(|host| {
        let mut content = vec![
            host.name.clone(),
            host.aliases.clone(),
            host.user.clone().unwrap_or_default(),
            host.destination.clone(),
            host.port.clone().unwrap_or_default(),
        ];
        if app.config.show_proxy_command {
            content.push(host.proxy_display());
        }

        content
            .iter()
            .map(|content| Cell::from(Text::from(content.clone())))
            .collect::<Row>()
    });

    let bar = " █ ";
    let t = Table::new(rows, app.table_columns_constraints.clone())
        .header(header)
        .row_highlight_style(selected_style)
        .highlight_symbol(Text::from(vec![
            "".into(),
            bar.into(),
            bar.into(),
            "".into(),
        ]))
        .highlight_spacing(HighlightSpacing::Always)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::new().fg(app.palette.c400))
                .border_type(BorderType::Rounded),
        );

    f.render_stateful_widget(t, area, &mut app.table_state);
}

fn render_footer(f: &mut Frame, app: &mut App, area: Rect) {
    let info_footer = Paragraph::new(Line::from(INFO_TEXT)).centered().block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::new().fg(app.palette.c400))
            .border_type(BorderType::Rounded),
    );
    f.render_widget(info_footer, area);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> AppConfig {
        AppConfig {
            config_paths: vec![
                crate::test_support::testdata("search_selection.conf")
                    .to_string_lossy()
                    .into_owned(),
            ],
            search_filter: None,
            sort_by_name: false,
            sort_by_levenshtein: false,
            show_proxy_command: false,
            command_template: None,
            use_source_config: false,
            write_config_paths: vec![
                crate::test_support::testdata("search_selection.conf")
                    .to_string_lossy()
                    .into_owned(),
            ],
            command_template_on_session_start: None,
            command_template_on_session_end: None,
            exit_after_ssh_session_ends: false,
        }
    }

    fn type_char(app: &mut App, c: char) {
        let ev = Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        app.handle_search_event(&ev);
    }

    #[test]
    fn test_prompt_keyboard_input_accepts_text_and_backspace() {
        let mut value = String::new();

        for character in "aer-host".chars() {
            assert_eq!(
                handle_prompt_key(
                    &mut value,
                    KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE)
                ),
                PromptKeyAction::Continue
            );
        }
        assert_eq!(value, "aer-host");

        assert_eq!(
            handle_prompt_key(
                &mut value,
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)
            ),
            PromptKeyAction::Continue
        );
        assert_eq!(value, "aer-hos");
        assert_eq!(
            handle_prompt_key(
                &mut value,
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
            ),
            PromptKeyAction::Submit
        );
    }

    #[test]
    fn test_prompt_keyboard_input_can_be_cancelled() {
        let mut value = "unchanged".to_string();

        assert_eq!(
            handle_prompt_key(&mut value, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            PromptKeyAction::Cancel
        );
        assert_eq!(
            handle_prompt_key(
                &mut value,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            PromptKeyAction::Cancel
        );
        assert_eq!(
            handle_prompt_key(
                &mut value,
                KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL)
            ),
            PromptKeyAction::Cancel
        );
        assert_eq!(value, "unchanged");
    }

    #[test]
    fn test_prompt_paste_stays_on_one_line() {
        let mut value = "host-".to_string();

        append_prompt_paste(&mut value, "one\r\ntwo\t");

        assert_eq!(value, "host-onetwo");
    }

    /// Regression test for <https://github.com/quantumsheep/sshs/issues/120>:
    /// a missing SSH config file used to surface a raw `Io(Os { .. })` debug
    /// error; it should now explain what's missing and how to fix it.
    #[test]
    fn test_missing_config_file_gives_actionable_error() {
        let mut config = test_config();
        config.config_paths = vec!["/nonexistent/path/to/config".to_string()];

        let message = match App::new(&config) {
            Ok(_) => panic!("expected App::new to fail for a missing config file"),
            Err(err) => err.to_string(),
        };

        assert!(
            message.contains("/nonexistent/path/to/config"),
            "error should mention the missing path: {message}"
        );
        assert!(
            !message.contains("Os {"),
            "error should not leak a raw Debug-formatted io::Error: {message}"
        );
    }

    #[test]
    fn test_missing_writable_config_can_be_created_from_the_ui() {
        let mut config = test_config();
        let missing = std::env::temp_dir()
            .join(format!("sshs-new-config-{}.conf", std::process::id()))
            .to_string_lossy()
            .into_owned();
        config.config_paths = vec![missing.clone()];
        config.write_config_paths = vec![missing];

        let app = App::new(&config).unwrap();

        assert!(app.hosts.is_empty());
    }

    /// Regression test for <https://github.com/quantumsheep/sshs/issues/154>:
    /// typing a search query used to keep the previously selected row index,
    /// which could point at an unrelated host once the list was refiltered.
    #[test]
    fn test_search_resets_selection_to_top_match() {
        let config = test_config();
        let mut app = App::new(&config).unwrap();

        // Sanity check: all 4 hosts are listed in file order before searching.
        assert_eq!(app.hosts.len(), 4);

        // Select the 2nd row ("other"), which won't match the search below.
        app.next();
        assert_eq!(app.table_state.selected(), Some(1));

        for c in "match".chars() {
            type_char(&mut app, c);
        }

        assert_eq!(app.hosts.len(), 3);
        assert_eq!(app.hosts.iter().next().unwrap().name, "match1");

        // The stale index (1) would previously stay selected, highlighting
        // "match2" instead of resetting to the top match "match1".
        assert_eq!(app.table_state.selected(), Some(0));
    }

    #[test]
    fn test_table_constraints_are_calculated() {
        let app = App::new(&test_config()).unwrap();

        assert_eq!(app.table_columns_constraints.len(), 5);
    }
}
