//! Fullscreen terminal screen state and optional Ghostty VT backend.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenColor {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// Parse a CSI repeat count, defaulting to 1 and clamping it to `limit`.
fn parse_csi_count(params: &str, limit: usize) -> usize {
    params
        .parse::<usize>()
        .unwrap_or(1)
        .max(1)
        .min(limit.max(1))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellStyle {
    pub fg: ScreenColor,
    pub bg: ScreenColor,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub reverse: bool,
}

impl Default for CellStyle {
    fn default() -> Self {
        Self {
            fg: ScreenColor::Default,
            bg: ScreenColor::Default,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            reverse: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub ch: char,
    pub style: CellStyle,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            style: CellStyle::default(),
        }
    }
}

/// Virtual screen buffer for TUI apps with per-cell styling
struct ScreenBuffer {
    grid: Vec<Vec<Cell>>,
    cursor_row: usize,
    cursor_col: usize,
    rows: usize,
    cols: usize,
    current_style: CellStyle,
    scroll_top: usize,
    scroll_bottom: usize,
    saved_cursor: Option<(usize, usize)>,
}

impl ScreenBuffer {
    fn new(rows: usize, cols: usize) -> Self {
        Self {
            grid: vec![vec![Cell::default(); cols]; rows],
            cursor_row: 0,
            cursor_col: 0,
            rows,
            cols,
            current_style: CellStyle::default(),
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
            saved_cursor: None,
        }
    }

    fn resize(&mut self, new_rows: usize, new_cols: usize) {
        if new_rows == self.rows && new_cols == self.cols {
            return;
        }
        let mut new_grid = vec![vec![Cell::default(); new_cols]; new_rows];
        let copy_rows = self.rows.min(new_rows);
        let copy_cols = self.cols.min(new_cols);
        for (new_row, old_row) in new_grid.iter_mut().zip(self.grid.iter()).take(copy_rows) {
            new_row[..copy_cols].copy_from_slice(&old_row[..copy_cols]);
        }
        self.grid = new_grid;
        self.rows = new_rows;
        self.cols = new_cols;
        self.scroll_bottom = new_rows.saturating_sub(1);
        self.cursor_row = self.cursor_row.min(new_rows.saturating_sub(1));
        self.cursor_col = self.cursor_col.min(new_cols.saturating_sub(1));
    }

    fn clear(&mut self) {
        let blank = Cell {
            ch: ' ',
            style: self.current_style,
        };
        for row in &mut self.grid {
            row.fill(blank);
        }
        self.cursor_row = 0;
        self.cursor_col = 0;
    }

    /// Extract the visible screen contents as plain text, trimming trailing
    /// whitespace on each row and leading/trailing blank rows.
    fn text(&self) -> String {
        let lines: Vec<String> = self
            .grid
            .iter()
            .map(|row| {
                let mut line: String = row.iter().map(|cell| cell.ch).collect();
                let trimmed_len = line.trim_end().len();
                line.truncate(trimmed_len);
                line
            })
            .collect();

        let first = lines.iter().position(|line| !line.is_empty());
        let last = lines.iter().rposition(|line| !line.is_empty());
        match (first, last) {
            (Some(first), Some(last)) if first <= last => lines[first..=last].join("\n"),
            _ => String::new(),
        }
    }

    fn clear_from_cursor_to_end_of_screen(&mut self) {
        let blank = Cell {
            ch: ' ',
            style: self.current_style,
        };
        if self.cursor_row < self.rows {
            for c in self.cursor_col..self.cols {
                self.grid[self.cursor_row][c] = blank;
            }
            for r in (self.cursor_row + 1)..self.rows {
                self.grid[r].fill(blank);
            }
        }
    }

    fn clear_from_start_to_cursor(&mut self) {
        let blank = Cell {
            ch: ' ',
            style: self.current_style,
        };
        for r in 0..self.cursor_row {
            self.grid[r].fill(blank);
        }
        if self.cursor_row < self.rows {
            for c in 0..=self.cursor_col.min(self.cols - 1) {
                self.grid[self.cursor_row][c] = blank;
            }
        }
    }

    fn clear_line_from_cursor(&mut self) {
        if self.cursor_row < self.rows {
            let blank = Cell {
                ch: ' ',
                style: self.current_style,
            };
            for c in self.cursor_col..self.cols {
                self.grid[self.cursor_row][c] = blank;
            }
        }
    }

    fn clear_line_to_cursor(&mut self) {
        if self.cursor_row < self.rows {
            let blank = Cell {
                ch: ' ',
                style: self.current_style,
            };
            for c in 0..=self.cursor_col.min(self.cols - 1) {
                self.grid[self.cursor_row][c] = blank;
            }
        }
    }

    fn clear_entire_line(&mut self) {
        if self.cursor_row < self.rows {
            let blank = Cell {
                ch: ' ',
                style: self.current_style,
            };
            self.grid[self.cursor_row].fill(blank);
        }
    }

    fn write_char(&mut self, ch: char) {
        match ch {
            '\n' => {
                if self.cursor_row >= self.scroll_bottom {
                    self.scroll_up(1);
                } else {
                    self.cursor_row += 1;
                }
                self.cursor_col = 0;
            }
            '\r' => {
                self.cursor_col = 0;
            }
            '\t' => {
                let next_tab = ((self.cursor_col / 8) + 1) * 8;
                self.cursor_col = next_tab.min(self.cols.saturating_sub(1));
            }
            '\x08' => {
                self.cursor_col = self.cursor_col.saturating_sub(1);
            }
            c if c >= ' ' && self.cursor_row < self.rows && self.cursor_col < self.cols => {
                self.grid[self.cursor_row][self.cursor_col] = Cell {
                    ch: c,
                    style: self.current_style,
                };
                self.cursor_col += 1;
                if self.cursor_col >= self.cols {
                    self.cursor_col = 0;
                    if self.cursor_row >= self.scroll_bottom {
                        self.scroll_up(1);
                    } else {
                        self.cursor_row += 1;
                    }
                }
            }
            _ => {}
        }
    }

    fn scroll_up(&mut self, n: usize) {
        let blank = Cell {
            ch: ' ',
            style: CellStyle::default(),
        };
        for _ in 0..n.min(self.rows) {
            if self.scroll_top < self.scroll_bottom && self.scroll_bottom < self.rows {
                for r in self.scroll_top..self.scroll_bottom {
                    self.grid[r] = self.grid[r + 1].clone();
                }
                self.grid[self.scroll_bottom].fill(blank);
            }
        }
    }

    fn scroll_down(&mut self, n: usize) {
        let blank = Cell {
            ch: ' ',
            style: CellStyle::default(),
        };
        for _ in 0..n.min(self.rows) {
            if self.scroll_top < self.scroll_bottom && self.scroll_bottom < self.rows {
                for r in (self.scroll_top + 1..=self.scroll_bottom).rev() {
                    self.grid[r] = self.grid[r - 1].clone();
                }
                self.grid[self.scroll_top].fill(blank);
            }
        }
    }

    fn insert_lines(&mut self, n: usize) {
        let blank = Cell {
            ch: ' ',
            style: CellStyle::default(),
        };
        for _ in 0..n.min(self.rows) {
            if self.cursor_row <= self.scroll_bottom && self.scroll_bottom < self.rows {
                for r in (self.cursor_row + 1..=self.scroll_bottom).rev() {
                    self.grid[r] = self.grid[r - 1].clone();
                }
                self.grid[self.cursor_row].fill(blank);
            }
        }
    }

    fn delete_lines(&mut self, n: usize) {
        let blank = Cell {
            ch: ' ',
            style: CellStyle::default(),
        };
        for _ in 0..n.min(self.rows) {
            if self.cursor_row <= self.scroll_bottom && self.scroll_bottom < self.rows {
                for r in self.cursor_row..self.scroll_bottom {
                    self.grid[r] = self.grid[r + 1].clone();
                }
                self.grid[self.scroll_bottom].fill(blank);
            }
        }
    }

    fn insert_chars(&mut self, n: usize) {
        if self.cursor_row < self.rows {
            let blank = Cell {
                ch: ' ',
                style: self.current_style,
            };
            for _ in 0..n.min(self.cols) {
                if self.cursor_col < self.cols {
                    self.grid[self.cursor_row].pop();
                    self.grid[self.cursor_row].insert(self.cursor_col, blank);
                }
            }
            self.grid[self.cursor_row].truncate(self.cols);
        }
    }

    fn delete_chars(&mut self, n: usize) {
        if self.cursor_row < self.rows {
            let blank = Cell {
                ch: ' ',
                style: self.current_style,
            };
            for _ in 0..n.min(self.cols) {
                if self.cursor_col < self.grid[self.cursor_row].len() {
                    self.grid[self.cursor_row].remove(self.cursor_col);
                    self.grid[self.cursor_row].push(blank);
                }
            }
            self.grid[self.cursor_row].truncate(self.cols);
        }
    }

    fn move_cursor(&mut self, row: usize, col: usize) {
        self.cursor_row = row.saturating_sub(1).min(self.rows.saturating_sub(1));
        self.cursor_col = col.saturating_sub(1).min(self.cols.saturating_sub(1));
    }
}

pub struct TuiScreen {
    /// Whether the overlay is currently active
    ghostty: Option<super::ghostty::GhosttyOverlay>,
    ghostty_dirty: bool,
    active: bool,
    /// The command being run in the overlay
    command: Option<String>,
    /// Virtual screen buffer
    screen_buffer: ScreenBuffer,
    /// Whether the TUI app has exited
    has_exited: bool,
    /// Last measured available size in character cells (rows, cols)
    last_size: Option<(u16, u16, u32, u32)>,
    parser: vte::Parser,
    cursor_visible: bool,
    application_cursor: bool,
    bracketed_paste: bool,
    /// When the overlay was activated (for grace-period exit detection)
    started_at: Option<std::time::Instant>,
    /// Whether the TUI app has entered alternate screen buffer
    saw_alt_screen_enter: bool,
}

impl Default for TuiScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl TuiScreen {
    /// Create a new TUI overlay
    pub fn new() -> Self {
        Self {
            ghostty: None,
            ghostty_dirty: false,
            active: false,
            command: None,
            screen_buffer: ScreenBuffer::new(50, 120),
            has_exited: false,
            last_size: None,
            parser: vte::Parser::new(),
            cursor_visible: true,
            application_cursor: false,
            bracketed_paste: false,
            started_at: None,
            saw_alt_screen_enter: false,
        }
    }

    /// Check if overlay is active
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Start the overlay with a command
    pub fn start(&mut self, command: String) {
        self.active = true;
        self.command = Some(command);
        self.parser = vte::Parser::new();
        self.cursor_visible = true;
        self.application_cursor = false;
        self.bracketed_paste = false;
        self.last_size = None;
        self.ghostty = std::env::var_os("MOSAICTERM_GHOSTTY_VT").and_then(|library| {
            match super::ghostty::GhosttyOverlay::load(
                std::path::Path::new(&library),
                self.screen_buffer.rows as u16,
                self.screen_buffer.cols as u16,
            ) {
                Ok(overlay) => Some(overlay),
                Err(error) => {
                    tracing::warn!("Could not use libghostty-vt: {error}");
                    None
                }
            }
        });
        self.ghostty_dirty = self.ghostty.is_some();
        self.screen_buffer.clear();
        self.has_exited = false;
        self.started_at = Some(std::time::Instant::now());
        self.saw_alt_screen_enter = false;
    }

    /// Stop the overlay
    pub fn stop(&mut self) {
        self.ghostty = None;
        self.ghostty_dirty = false;
        self.active = false;
        self.command = None;
        self.screen_buffer.clear();
        self.has_exited = false;
        self.started_at = None;
        self.saw_alt_screen_enter = false;
    }

    /// Whether the overlay is still in the startup grace period (ignore exit sequences)
    pub fn in_grace_period(&self) -> bool {
        self.started_at
            .map(|t| t.elapsed() < std::time::Duration::from_millis(800))
            .unwrap_or(false)
    }

    /// Record that we saw the alt screen enter sequence
    pub fn note_alt_screen_enter(&mut self) {
        self.saw_alt_screen_enter = true;
    }

    /// Whether the TUI app has entered alternate screen at least once
    pub fn saw_alt_screen(&self) -> bool {
        self.saw_alt_screen_enter
    }

    /// Get the command being run
    pub fn command(&self) -> Option<&str> {
        self.command.as_deref()
    }

    /// Mark that the TUI app has exited
    pub fn mark_exited(&mut self) {
        self.has_exited = true;
    }

    /// Check if the TUI app has exited
    pub fn has_exited(&self) -> bool {
        self.has_exited
    }

    /// Snapshot the current screen contents as plain text.
    ///
    /// Used to preserve output for commands that never enter the alternate
    /// screen (for example, a failed TUI command or a short-lived program).
    pub fn screen_text(&mut self) -> String {
        self.refresh_ghostty_screen();
        self.screen_buffer.text()
    }

    /// Get the current buffer dimensions for PTY size reporting
    pub fn buffer_size(&self) -> (usize, usize) {
        (self.screen_buffer.rows, self.screen_buffer.cols)
    }

    /// Resize the screen model and its optional emulator to match the visible grid.
    pub fn resize(&mut self, rows: u16, cols: u16, cell_width: u32, cell_height: u32) {
        let geometry = (
            rows.max(1),
            cols.max(1),
            cell_width.max(1),
            cell_height.max(1),
        );
        if self.last_size == Some(geometry) {
            return;
        }
        self.last_size = Some(geometry);
        let (rows, cols, cell_width, cell_height) = geometry;
        self.screen_buffer.resize(rows.into(), cols.into());
        if let Some(terminal) = &mut self.ghostty {
            if let Err(error) = terminal.resize(rows, cols, cell_width, cell_height) {
                tracing::warn!("Could not resize libghostty-vt: {error}");
            }
            self.ghostty_dirty = true;
        }
    }

    pub fn rows(&self) -> impl Iterator<Item = &[Cell]> {
        self.screen_buffer.grid.iter().map(Vec::as_slice)
    }

    pub fn cursor(&self) -> Option<(u16, u16)> {
        self.cursor_visible.then_some((
            self.screen_buffer.cursor_col as u16,
            self.screen_buffer.cursor_row as u16,
        ))
    }

    pub fn application_cursor(&self) -> bool {
        self.application_cursor
    }

    pub fn bracketed_paste(&self) -> bool {
        self.bracketed_paste
    }

    /// Add raw output data and process ANSI sequences
    pub fn add_raw_output(&mut self, data: &[u8]) {
        if let Some(terminal) = &mut self.ghostty {
            terminal.write(data);
            self.ghostty_dirty = true;
        }
        // Track input modes in both engines. The fallback screen also handles the byte stream
        // when the Ghostty renderer is unavailable.
        let mut parser = std::mem::take(&mut self.parser);
        parser.advance(self, data);
        self.parser = parser;
    }

    /// Bytes the active engine generated in response to terminal queries.
    pub fn take_pty_replies(&mut self) -> Vec<u8> {
        self.ghostty
            .as_mut()
            .map(|terminal| terminal.take_replies())
            .unwrap_or_default()
    }

    pub fn refresh_ghostty_screen(&mut self) {
        if !std::mem::take(&mut self.ghostty_dirty) {
            return;
        }
        if let Some(terminal) = &self.ghostty {
            match terminal.snapshot() {
                Ok(snapshot) => {
                    self.screen_buffer.clear();
                    vte::Parser::new().advance(self, &snapshot);
                }
                Err(error) => tracing::warn!("Could not read libghostty-vt screen: {error}"),
            }
        }
    }

    #[cfg(test)]
    fn process_ansi_text(&mut self, text: &str) {
        self.add_raw_output(text.as_bytes());
    }

    /// Handle CSI (Control Sequence Introducer) commands
    fn handle_csi_command(&mut self, params: &str, cmd: char) {
        let clean_params = params.trim_start_matches('?').trim_start_matches('>');

        match cmd {
            'H' | 'f' => {
                let parts: Vec<&str> = clean_params.split(';').collect();
                let row = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1);
                let col = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
                self.screen_buffer.move_cursor(row, col);
            }
            'A' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.rows);
                self.screen_buffer.cursor_row = self.screen_buffer.cursor_row.saturating_sub(n);
            }
            'B' | 'e' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.rows);
                self.screen_buffer.cursor_row = self
                    .screen_buffer
                    .cursor_row
                    .saturating_add(n)
                    .min(self.screen_buffer.rows.saturating_sub(1));
            }
            'C' | 'a' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.cols);
                self.screen_buffer.cursor_col = self
                    .screen_buffer
                    .cursor_col
                    .saturating_add(n)
                    .min(self.screen_buffer.cols.saturating_sub(1));
            }
            'D' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.cols);
                self.screen_buffer.cursor_col = self.screen_buffer.cursor_col.saturating_sub(n);
            }
            'E' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.rows);
                self.screen_buffer.cursor_row = self
                    .screen_buffer
                    .cursor_row
                    .saturating_add(n)
                    .min(self.screen_buffer.rows.saturating_sub(1));
                self.screen_buffer.cursor_col = 0;
            }
            'F' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.rows);
                self.screen_buffer.cursor_row = self.screen_buffer.cursor_row.saturating_sub(n);
                self.screen_buffer.cursor_col = 0;
            }
            'G' | '`' => {
                let col: usize = clean_params.parse().unwrap_or(1);
                self.screen_buffer.cursor_col = col
                    .saturating_sub(1)
                    .min(self.screen_buffer.cols.saturating_sub(1));
            }
            'd' => {
                let row: usize = clean_params.parse().unwrap_or(1);
                self.screen_buffer.cursor_row = row
                    .saturating_sub(1)
                    .min(self.screen_buffer.rows.saturating_sub(1));
            }
            'J' => {
                let mode: u8 = clean_params.parse().unwrap_or(0);
                match mode {
                    0 => self.screen_buffer.clear_from_cursor_to_end_of_screen(),
                    1 => self.screen_buffer.clear_from_start_to_cursor(),
                    2 | 3 => self.screen_buffer.clear(),
                    _ => {}
                }
            }
            'K' => {
                let mode: u8 = clean_params.parse().unwrap_or(0);
                match mode {
                    0 => self.screen_buffer.clear_line_from_cursor(),
                    1 => self.screen_buffer.clear_line_to_cursor(),
                    2 => self.screen_buffer.clear_entire_line(),
                    _ => {}
                }
            }
            'm' => {
                self.handle_sgr(clean_params);
            }
            'r' => {
                let parts: Vec<&str> = clean_params.split(';').collect();
                let top = parts
                    .first()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1);
                let bottom = parts
                    .get(1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(self.screen_buffer.rows);
                self.screen_buffer.scroll_top = top.saturating_sub(1);
                self.screen_buffer.scroll_bottom =
                    (bottom.saturating_sub(1)).min(self.screen_buffer.rows.saturating_sub(1));
                self.screen_buffer.cursor_row = 0;
                self.screen_buffer.cursor_col = 0;
            }
            'S' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.rows);
                self.screen_buffer.scroll_up(n);
            }
            'T' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.rows);
                self.screen_buffer.scroll_down(n);
            }
            'L' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.rows);
                self.screen_buffer.insert_lines(n);
            }
            'M' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.rows);
                self.screen_buffer.delete_lines(n);
            }
            '@' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.cols);
                self.screen_buffer.insert_chars(n);
            }
            'P' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.cols);
                self.screen_buffer.delete_chars(n);
            }
            'X' => {
                let n = parse_csi_count(clean_params, self.screen_buffer.cols);
                let row = self.screen_buffer.cursor_row;
                let col = self.screen_buffer.cursor_col;
                if row < self.screen_buffer.rows {
                    let blank = Cell {
                        ch: ' ',
                        style: self.screen_buffer.current_style,
                    };
                    for c in col..col.saturating_add(n).min(self.screen_buffer.cols) {
                        self.screen_buffer.grid[row][c] = blank;
                    }
                }
            }
            's' => {
                self.screen_buffer.saved_cursor =
                    Some((self.screen_buffer.cursor_row, self.screen_buffer.cursor_col));
            }
            'u' => {
                if let Some((r, c)) = self.screen_buffer.saved_cursor {
                    self.screen_buffer.cursor_row = r;
                    self.screen_buffer.cursor_col = c;
                }
            }
            'h' | 'l' => {
                // DEC private mode set/reset
                let set = cmd == 'h';
                for p in params.replace('?', "").split(';') {
                    match p.trim() {
                        "1049" | "47" | "1047" => {
                            // Alternate screen buffer
                            if set {
                                self.screen_buffer.clear();
                            }
                        }
                        "25" => {
                            // Cursor visibility (not visually rendered yet)
                        }
                        "1" => {
                            // Application cursor keys mode
                        }
                        "7" => {
                            // Auto-wrap mode
                        }
                        _ => {}
                    }
                }
            }
            'n' | 'c' => {
                // Device status reports / device attributes - consumed
            }
            _ => {}
        }
    }

    /// Handle SGR (Select Graphic Rendition) parameters
    fn handle_sgr(&mut self, params: &str) {
        if params.is_empty() {
            self.screen_buffer.current_style = CellStyle::default();
            return;
        }

        let codes: Vec<u16> = params.split(';').filter_map(|s| s.parse().ok()).collect();

        let mut i = 0;
        while i < codes.len() {
            match codes[i] {
                0 => self.screen_buffer.current_style = CellStyle::default(),
                1 => self.screen_buffer.current_style.bold = true,
                2 => self.screen_buffer.current_style.dim = true,
                3 => self.screen_buffer.current_style.italic = true,
                4 => self.screen_buffer.current_style.underline = true,
                7 => self.screen_buffer.current_style.reverse = true,
                21 | 22 => {
                    self.screen_buffer.current_style.bold = false;
                    self.screen_buffer.current_style.dim = false;
                }
                23 => self.screen_buffer.current_style.italic = false,
                24 => self.screen_buffer.current_style.underline = false,
                27 => self.screen_buffer.current_style.reverse = false,
                30..=37 => {
                    self.screen_buffer.current_style.fg =
                        ScreenColor::Indexed((codes[i] - 30) as u8);
                }
                38 => {
                    if i + 2 < codes.len() && codes[i + 1] == 5 {
                        self.screen_buffer.current_style.fg =
                            ScreenColor::Indexed(codes[i + 2] as u8);
                        i += 2;
                    } else if i + 4 < codes.len() && codes[i + 1] == 2 {
                        self.screen_buffer.current_style.fg = ScreenColor::Rgb(
                            codes[i + 2] as u8,
                            codes[i + 3] as u8,
                            codes[i + 4] as u8,
                        );
                        i += 4;
                    }
                }
                39 => self.screen_buffer.current_style.fg = ScreenColor::Default,
                40..=47 => {
                    self.screen_buffer.current_style.bg =
                        ScreenColor::Indexed((codes[i] - 40) as u8);
                }
                48 => {
                    if i + 2 < codes.len() && codes[i + 1] == 5 {
                        self.screen_buffer.current_style.bg =
                            ScreenColor::Indexed(codes[i + 2] as u8);
                        i += 2;
                    } else if i + 4 < codes.len() && codes[i + 1] == 2 {
                        self.screen_buffer.current_style.bg = ScreenColor::Rgb(
                            codes[i + 2] as u8,
                            codes[i + 3] as u8,
                            codes[i + 4] as u8,
                        );
                        i += 4;
                    }
                }
                49 => self.screen_buffer.current_style.bg = ScreenColor::Default,
                90..=97 => {
                    self.screen_buffer.current_style.fg =
                        ScreenColor::Indexed((codes[i] - 82) as u8);
                }
                100..=107 => {
                    self.screen_buffer.current_style.bg =
                        ScreenColor::Indexed((codes[i] - 92) as u8);
                }
                _ => {}
            }
            i += 1;
        }
    }
}

impl vte::Perform for TuiScreen {
    fn print(&mut self, ch: char) {
        self.screen_buffer.write_char(ch);
    }

    fn execute(&mut self, byte: u8) {
        if matches!(byte, b'\r' | b'\n' | b'\t' | 0x08) {
            self.screen_buffer.write_char(char::from(byte));
        }
    }

    fn csi_dispatch(
        &mut self,
        params: &vte::Params,
        intermediates: &[u8],
        ignore: bool,
        action: char,
    ) {
        if ignore {
            return;
        }
        if intermediates == b"?" && matches!(action, 'h' | 'l') {
            for param in params.iter().filter_map(|group| group.first()) {
                let enabled = action == 'h';
                match param {
                    1 => self.application_cursor = enabled,
                    25 => self.cursor_visible = enabled,
                    2004 => self.bracketed_paste = enabled,
                    _ => {}
                }
            }
        }
        if intermediates.is_empty() || intermediates == b"?" {
            let raw = params
                .iter()
                .map(|group| group.first().copied().unwrap_or(0).to_string())
                .collect::<Vec<_>>()
                .join(";");
            self.handle_csi_command(&raw, action);
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        if ignore || !intermediates.is_empty() {
            return;
        }
        let screen = &mut self.screen_buffer;
        match byte {
            b'7' => screen.saved_cursor = Some((screen.cursor_row, screen.cursor_col)),
            b'8' => {
                if let Some((row, col)) = screen.saved_cursor {
                    screen.move_cursor(row, col);
                }
            }
            b'M' if screen.cursor_row == screen.scroll_top => screen.scroll_down(1),
            b'M' => screen.cursor_row = screen.cursor_row.saturating_sub(1),
            b'D' | b'E' => {
                if screen.cursor_row >= screen.scroll_bottom {
                    screen.scroll_up(1);
                } else {
                    screen.cursor_row += 1;
                }
                if byte == b'E' {
                    screen.cursor_col = 0;
                }
            }
            b'c' => {
                screen.clear();
                self.application_cursor = false;
                self.cursor_visible = true;
                self.bracketed_paste = false;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_text(buffer: &ScreenBuffer) -> String {
        buffer
            .grid
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| c.ch)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_screen_buffer_new() {
        let buffer = ScreenBuffer::new(10, 20);
        assert_eq!(buffer.rows, 10);
        assert_eq!(buffer.cols, 20);
        assert_eq!(buffer.cursor_row, 0);
        assert_eq!(buffer.cursor_col, 0);
    }

    #[test]
    fn test_screen_buffer_clear() {
        let mut buffer = ScreenBuffer::new(5, 10);
        buffer.write_char('a');
        buffer.clear();
        assert_eq!(buffer.cursor_row, 0);
        assert_eq!(buffer.cursor_col, 0);
        let rendered = render_text(&buffer);
        assert!(rendered.trim().is_empty() || rendered.chars().all(|c| c == ' ' || c == '\n'));
    }

    #[test]
    fn test_screen_buffer_write_char() {
        let mut buffer = ScreenBuffer::new(5, 10);
        buffer.write_char('a');
        assert_eq!(buffer.cursor_col, 1);
        buffer.write_char('b');
        assert_eq!(buffer.cursor_col, 2);
    }

    #[test]
    fn test_screen_buffer_newline() {
        let mut buffer = ScreenBuffer::new(5, 10);
        buffer.write_char('\n');
        assert_eq!(buffer.cursor_row, 1);
        assert_eq!(buffer.cursor_col, 0);
    }

    #[test]
    fn test_screen_buffer_carriage_return() {
        let mut buffer = ScreenBuffer::new(5, 10);
        buffer.write_char('a');
        buffer.write_char('\r');
        assert_eq!(buffer.cursor_col, 0);
    }

    #[test]
    fn test_screen_buffer_tab() {
        let mut buffer = ScreenBuffer::new(5, 20);
        buffer.write_char('\t');
        assert_eq!(buffer.cursor_col, 8);
    }

    #[test]
    fn test_screen_buffer_wrap() {
        let mut buffer = ScreenBuffer::new(5, 3);
        buffer.write_char('a');
        buffer.write_char('b');
        buffer.write_char('c');
        buffer.write_char('d');
        assert_eq!(buffer.cursor_row, 1);
        assert_eq!(buffer.cursor_col, 1);
    }

    #[test]
    fn test_screen_buffer_move_cursor() {
        let mut buffer = ScreenBuffer::new(10, 20);
        buffer.move_cursor(5, 10);
        assert_eq!(buffer.cursor_row, 4);
        assert_eq!(buffer.cursor_col, 9);
    }

    #[test]
    fn test_screen_buffer_render_text() {
        let mut buffer = ScreenBuffer::new(5, 10);
        for ch in "Hello".chars() {
            buffer.write_char(ch);
        }
        buffer.write_char('\n');
        for ch in "World".chars() {
            buffer.write_char(ch);
        }
        let rendered = render_text(&buffer);
        assert!(rendered.contains("Hello"));
        assert!(rendered.contains("World"));
    }

    #[test]
    fn test_screen_buffer_resize() {
        let mut buffer = ScreenBuffer::new(5, 10);
        buffer.write_char('X');
        buffer.resize(10, 20);
        assert_eq!(buffer.rows, 10);
        assert_eq!(buffer.cols, 20);
        assert_eq!(buffer.grid[0][0].ch, 'X');
    }

    #[test]
    fn test_clear_modes() {
        let mut buffer = ScreenBuffer::new(5, 10);
        for ch in "Hello".chars() {
            buffer.write_char(ch);
        }
        buffer.move_cursor(1, 3);
        buffer.clear_line_from_cursor();
        assert_eq!(buffer.grid[0][0].ch, 'H');
        assert_eq!(buffer.grid[0][1].ch, 'e');
        assert_eq!(buffer.grid[0][4].ch, ' ');
    }

    #[test]
    fn test_scroll_region() {
        let mut buffer = ScreenBuffer::new(5, 10);
        buffer.scroll_top = 1;
        buffer.scroll_bottom = 3;
        for ch in "Line0".chars() {
            buffer.write_char(ch);
        }
        buffer.move_cursor(2, 1);
        for ch in "Line1".chars() {
            buffer.write_char(ch);
        }
        buffer.scroll_up(1);
        assert_eq!(buffer.grid[0][0].ch, 'L');
    }

    #[test]
    fn test_sgr_colors() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("\x1b[31mRed\x1b[0mNormal");
        assert_eq!(
            overlay.screen_buffer.grid[0][0].style.fg,
            ScreenColor::Indexed(1)
        );
        assert_eq!(
            overlay.screen_buffer.grid[0][3].style.fg,
            ScreenColor::Default
        );
    }

    #[test]
    fn test_sgr_bold_reverse() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("\x1b[1;7mBR\x1b[0m");
        assert!(overlay.screen_buffer.grid[0][0].style.bold);
        assert!(overlay.screen_buffer.grid[0][0].style.reverse);
    }

    #[test]
    fn test_cursor_movement_csi() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("\x1b[5;10Hx");
        assert_eq!(overlay.screen_buffer.grid[4][9].ch, 'x');

        overlay.process_ansi_text("\x1b[2Ay");
        assert_eq!(overlay.screen_buffer.cursor_row, 2);
    }

    #[test]
    fn test_erase_in_display_modes() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("ABCDE\x1b[1;3H\x1b[0J");
        assert_eq!(overlay.screen_buffer.grid[0][0].ch, 'A');
        assert_eq!(overlay.screen_buffer.grid[0][1].ch, 'B');
        assert_eq!(overlay.screen_buffer.grid[0][4].ch, ' ');
    }

    #[test]
    fn test_erase_in_line_modes() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("ABCDE\x1b[1;3H\x1b[1K");
        assert_eq!(overlay.screen_buffer.grid[0][0].ch, ' ');
        assert_eq!(overlay.screen_buffer.grid[0][1].ch, ' ');
        assert_eq!(overlay.screen_buffer.grid[0][2].ch, ' ');
        assert_eq!(overlay.screen_buffer.grid[0][3].ch, 'D');
    }

    #[test]
    fn test_insert_delete_lines() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("AAA\nBBB\nCCC");
        overlay.screen_buffer.cursor_row = 1;
        overlay.screen_buffer.insert_lines(1);
        assert_eq!(overlay.screen_buffer.grid[1][0].ch, ' ');
        assert_eq!(overlay.screen_buffer.grid[2][0].ch, 'B');
    }

    #[test]
    fn test_tui_overlay_new() {
        let overlay = TuiScreen::new();
        assert!(!overlay.is_active());
        assert!(overlay.command().is_none());
        assert!(!overlay.has_exited());
    }

    #[test]
    fn test_tui_overlay_start() {
        let mut overlay = TuiScreen::new();
        overlay.start("vim".to_string());
        assert!(overlay.is_active());
        assert_eq!(overlay.command(), Some("vim"));
        assert!(!overlay.has_exited());
    }

    #[test]
    fn test_tui_overlay_stop() {
        let mut overlay = TuiScreen::new();
        overlay.start("vim".to_string());
        overlay.stop();
        assert!(!overlay.is_active());
        assert!(overlay.command().is_none());
        assert!(!overlay.has_exited());
    }

    #[test]
    fn test_tui_overlay_mark_exited() {
        let mut overlay = TuiScreen::new();
        overlay.start("vim".to_string());
        overlay.mark_exited();
        assert!(overlay.has_exited());
        assert!(overlay.is_active());
    }

    #[test]
    fn test_tui_overlay_add_raw_output() {
        let mut overlay = TuiScreen::new();
        overlay.add_raw_output(b"Hello\nWorld");
    }

    #[test]
    fn test_tui_overlay_screen_text_snapshot() {
        let mut overlay = TuiScreen::new();
        overlay.add_raw_output(b"line one\nline two");
        assert_eq!(overlay.screen_text(), "line one\nline two");
    }

    #[test]
    fn test_tui_overlay_process_ansi_clear() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("Hello\x1b[2JWorld");
        let rendered = render_text(&overlay.screen_buffer);
        assert!(rendered.contains("World"));
        assert!(!rendered.contains("Hello"));
    }

    #[test]
    fn test_tui_overlay_ansi_cursor_position() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("\x1b[5;10HTest");
        let rendered = render_text(&overlay.screen_buffer);
        assert!(rendered.contains("Test"));
    }

    #[test]
    fn test_tui_overlay_256_color() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("\x1b[38;5;196mRed256\x1b[0m");
        let expected = ScreenColor::Indexed(196);
        assert_eq!(overlay.screen_buffer.grid[0][0].style.fg, expected);
    }

    #[test]
    fn test_tui_overlay_truecolor() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("\x1b[38;2;100;150;200mTC\x1b[0m");
        assert_eq!(
            overlay.screen_buffer.grid[0][0].style.fg,
            ScreenColor::Rgb(100, 150, 200)
        );
    }

    #[test]
    fn test_tui_overlay_default() {
        let overlay = TuiScreen::default();
        assert!(!overlay.is_active());
    }

    #[test]
    fn test_large_csi_cursor_counts_saturate() {
        let mut overlay = TuiScreen::new();
        let huge = usize::MAX;

        overlay.process_ansi_text(&format!("\x1b[{huge}B"));
        assert_eq!(
            overlay.screen_buffer.cursor_row,
            overlay.screen_buffer.rows - 1
        );

        overlay.process_ansi_text(&format!("\x1b[{huge}C"));
        assert_eq!(
            overlay.screen_buffer.cursor_col,
            overlay.screen_buffer.cols - 1
        );

        overlay.process_ansi_text(&format!("\x1b[{huge}E"));
        assert_eq!(
            overlay.screen_buffer.cursor_row,
            overlay.screen_buffer.rows - 1
        );
        assert_eq!(overlay.screen_buffer.cursor_col, 0);
    }

    #[test]
    fn test_large_csi_erase_chars_count_saturates() {
        let mut overlay = TuiScreen::new();
        overlay.process_ansi_text("ABCDEF\x1b[1;4H");
        overlay.process_ansi_text(&format!("\x1b[{}X", usize::MAX));
        assert_eq!(overlay.screen_buffer.grid[0][2].ch, 'C');
        assert_eq!(overlay.screen_buffer.grid[0][3].ch, ' ');
        assert_eq!(overlay.screen_buffer.grid[0][5].ch, ' ');
    }

    #[test]
    fn test_large_csi_repeat_counts_are_clamped() {
        let mut overlay = TuiScreen::new();
        let huge = usize::MAX;

        // These must complete immediately instead of looping `huge` times.
        for cmd in ['S', 'T', 'L', 'M', '@', 'P', 'X', 'B', 'C', 'E'] {
            overlay.process_ansi_text(&format!("\x1b[{huge}{cmd}"));
        }
        assert!(overlay.screen_buffer.cursor_row < overlay.screen_buffer.rows);
        assert!(overlay.screen_buffer.cursor_col < overlay.screen_buffer.cols);
    }

    #[test]
    fn test_csi_parameter_length_is_bounded() {
        let mut overlay = TuiScreen::new();
        let long_params = "9".repeat(10_000);
        overlay.process_ansi_text(&format!("\x1b[{long_params}A"));
        overlay.process_ansi_text("ok");
        assert_eq!(overlay.screen_buffer.grid[0][0].ch, 'o');
        assert_eq!(overlay.screen_buffer.grid[0][1].ch, 'k');
    }

    #[test]
    fn test_buffer_size() {
        let overlay = TuiScreen::new();
        let (rows, cols) = overlay.buffer_size();
        assert_eq!(rows, 50);
        assert_eq!(cols, 120);
    }
}
