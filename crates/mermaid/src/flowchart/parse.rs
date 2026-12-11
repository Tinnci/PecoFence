//! Mermaid `flowchart` / `graph` statement parser.

use super::*;

#[derive(Default)]
struct FlowBuilder {
    nodes: Vec<Node>,
    index: HashMap<String, usize>,
    edges: Vec<Edge>,
    clusters: Vec<Cluster>,
    open: Vec<usize>,
}

impl FlowBuilder {
    fn node(&mut self, id: &str, label: Option<(String, Shape)>) -> Result<usize, ErrorKind> {
        let cluster = self.open.last().copied();
        if let Some(&index) = self.index.get(id) {
            let node = &mut self.nodes[index];
            node.cluster = node.cluster.or(cluster);
            if let Some((label, shape)) = label {
                self.nodes[index].label = label;
                self.nodes[index].shape = shape;
            }
            return Ok(index);
        }
        if self.nodes.len() >= MAX_NODES {
            return Err(ErrorKind::TooLarge);
        }
        let (label, shape) = label.unwrap_or_else(|| (id.to_string(), Shape::Rect));
        self.index.insert(id.to_string(), self.nodes.len());
        self.nodes.push(Node {
            id: id.to_string(),
            label,
            shape,
            cluster,
        });
        Ok(self.nodes.len() - 1)
    }

    /// `subgraph id[Title]`, `subgraph "Title"` or `subgraph Title`.
    fn subgraph(&mut self, header: &str) -> Result<(), ErrorKind> {
        if self.clusters.len() >= MAX_NODES {
            return Err(ErrorKind::TooLarge);
        }
        let title = match header.find('[') {
            Some(open) if header.ends_with(']') => &header[open + 1..header.len() - 1],
            _ => header,
        };
        self.open.push(self.clusters.len());
        self.clusters.push(Cluster {
            title: clean_label(title),
            parent: self.open.iter().rev().nth(1).copied(),
        });
        Ok(())
    }
}

const IGNORED_STATEMENTS: [&str; 6] = [
    "style ",
    "classDef ",
    "class ",
    "linkStyle ",
    "click ",
    "direction ",
];

pub(crate) fn parse(
    source: &Source,
    warnings: &mut Vec<Diagnostic>,
) -> Result<Diagram, Diagnostic> {
    let (header_line, line) = source.lines[0];
    // `graph TD; A --> B` may carry statements after the header.
    let header = statements(line).first().copied().unwrap_or(line);
    let direction = match header.split_whitespace().nth(1).unwrap_or("TB") {
        "LR" => Direction::LeftRight,
        "RL" => Direction::RightLeft,
        "BT" => Direction::BottomTop,
        "TB" | "TD" => Direction::TopBottom,
        _ => return Err(error(header_line, ErrorKind::UnexpectedText, header)),
    };
    let mut builder = FlowBuilder::default();
    for (k, &(number, line)) in source.lines.iter().enumerate() {
        for statement in statements(line).into_iter().skip(usize::from(k == 0)) {
            let result = if statement == "end" {
                builder.open.pop();
                Ok(())
            } else if let Some(header) = statement
                .strip_prefix("subgraph")
                .filter(|h| h.is_empty() || h.starts_with(char::is_whitespace))
            {
                builder.subgraph(header.trim())
            } else if let Some(p) = IGNORED_STATEMENTS
                .iter()
                .find(|p| statement.starts_with(*p))
            {
                let kind = ErrorKind::IgnoredStyle(p.trim().into());
                warnings.push(diagnostic(number, kind, line, Severity::Info));
                Ok(())
            } else {
                parse_statement(&mut builder, statement)
            };
            result.map_err(|kind| error(number, kind, line))?;
        }
    }
    Ok(Diagram::Flowchart(Flowchart {
        title: source.title.clone(),
        direction,
        nodes: builder.nodes,
        edges: builder.edges,
        clusters: builder.clusters,
    }))
}

/// `A & B --> C -- text --> D` : node groups joined by links.
fn parse_statement(builder: &mut FlowBuilder, statement: &str) -> Result<(), ErrorKind> {
    let mut cursor = Cursor {
        text: statement,
        at: 0,
    };
    let mut previous = parse_group(builder, &mut cursor)?;
    loop {
        cursor.skip_spaces();
        if cursor.done() {
            return Ok(());
        }
        let link = parse_link(&mut cursor)?;
        cursor.skip_spaces();
        if cursor.done() {
            return Err(ErrorKind::MissingTarget);
        }
        let next = parse_group(builder, &mut cursor)?;
        for &from in &previous {
            for &to in &next {
                if builder.edges.len() >= MAX_EDGES {
                    return Err(ErrorKind::TooLarge);
                }
                builder.edges.push(Edge {
                    from,
                    to,
                    label: link.label.clone(),
                    stroke: link.stroke,
                    arrow: link.arrow,
                });
            }
        }
        previous = next;
    }
}

struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl Cursor<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }
    fn done(&self) -> bool {
        self.at >= self.text.len()
    }
    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }
    fn eat(&mut self, token: &str) -> bool {
        if self.rest().starts_with(token) {
            self.at += token.len();
            true
        } else {
            false
        }
    }
}

fn id_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || (!c.is_ascii() && !c.is_whitespace())
}

fn parse_group(builder: &mut FlowBuilder, cursor: &mut Cursor) -> Result<Vec<usize>, ErrorKind> {
    let mut group = vec![parse_node(builder, cursor)?];
    loop {
        let save = cursor.at;
        cursor.skip_spaces();
        if cursor.eat("&") {
            cursor.skip_spaces();
            group.push(parse_node(builder, cursor)?);
        } else {
            cursor.at = save;
            return Ok(group);
        }
    }
}

fn parse_node(builder: &mut FlowBuilder, cursor: &mut Cursor) -> Result<usize, ErrorKind> {
    let start = cursor.at;
    while cursor.peek().is_some_and(id_char) {
        cursor.bump();
    }
    let id = &cursor.text[start..cursor.at];
    if id.is_empty() {
        return Err(if cursor.done() {
            ErrorKind::MissingTarget
        } else {
            ErrorKind::UnexpectedText
        });
    }
    // Longest openers first so `((` is not read as `(`.
    const SHAPES: [(&str, &str, Shape); 10] = [
        ("(((", ")))", Shape::Circle),
        ("((", "))", Shape::Circle),
        ("([", "])", Shape::Stadium),
        ("[[", "]]", Shape::Rect),
        ("[(", ")]", Shape::Rect),
        ("{{", "}}", Shape::Diamond),
        ("[", "]", Shape::Rect),
        ("(", ")", Shape::Round),
        ("{", "}", Shape::Diamond),
        (">", "]", Shape::Rect),
    ];
    let mut label = None;
    for (open, close, shape) in SHAPES {
        if cursor.eat(open) {
            let rest = cursor.rest();
            let end = label_end(rest, close).ok_or(ErrorKind::UnclosedLabel)?;
            let text = clean_label(&rest[..end]);
            cursor.at += end + close.len();
            label = Some((text, shape));
            break;
        }
    }
    // `:::class` suffixes only style the node.
    if cursor.eat(":::") {
        while cursor.peek().is_some_and(id_char) {
            cursor.bump();
        }
    }
    builder.node(id, label)
}

/// Where a label that `close` ends stops: after the closing quote when it is quoted,
/// so the delimiter may appear inside the quotes.
fn label_end(rest: &str, close: &str) -> Option<usize> {
    match rest.strip_prefix('"') {
        Some(quoted) => quoted
            .find('"')
            .map(|q| q + 2)
            .filter(|&q| rest[q..].trim_start().starts_with(close))
            .map(|q| q + rest[q..].len() - rest[q..].trim_start().len()),
        None => rest.find(close),
    }
}

fn clean_label(raw: &str) -> String {
    let text = unquote(raw.trim())
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n");
    decode_entities(&text)
        .chars()
        .take(MAX_LABEL_CHARS)
        .collect()
}

struct Link {
    label: Option<String>,
    stroke: Stroke,
    arrow: bool,
}

fn parse_link(cursor: &mut Cursor) -> Result<Link, ErrorKind> {
    let bidirectional = cursor.eat("<");
    let start = cursor.at;
    while cursor.peek().is_some_and(|c| matches!(c, '-' | '=' | '.')) {
        cursor.bump();
    }
    let run = &cursor.text[start..cursor.at];
    if run.len() < 2 && !(run == "-" && cursor.peek() == Some('.')) {
        return Err(ErrorKind::UnexpectedText);
    }
    let stroke = |run: &str| {
        if run.contains('.') {
            Stroke::Dotted
        } else if run.contains('=') {
            Stroke::Thick
        } else {
            Stroke::Solid
        }
    };
    let head = |cursor: &mut Cursor| -> bool {
        if cursor.eat(">") {
            return true;
        }
        // `--x` / `--o` heads; draw them as plain arrows.
        let rest = cursor.rest();
        if (rest.starts_with('x') || rest.starts_with('o'))
            && rest[1..]
                .chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || c == '|')
        {
            cursor.bump();
            return true;
        }
        false
    };
    let mut arrow = head(cursor);
    let mut label = None;
    if !arrow && cursor.peek().is_some_and(char::is_whitespace) && matches!(run, "--" | "==" | "-.")
    {
        // `A -- text --> B`: the label runs up to the closing link.
        let rest = cursor.rest();
        let closers = ["-->", "---", ".->", ".-", "==>", "==="];
        let (index, closer) = closers
            .iter()
            .filter_map(|c| rest.find(c).map(|i| (i, *c)))
            .min_by_key(|(i, _)| *i)
            .ok_or(ErrorKind::MissingTarget)?;
        label = Some(clean_label(&rest[..index]));
        cursor.at += index + closer.len();
        while cursor.peek().is_some_and(|c| matches!(c, '-' | '=' | '.')) {
            cursor.bump();
        }
        arrow = closer.ends_with('>') || head(cursor);
    }
    cursor.skip_spaces();
    if cursor.eat("|") {
        let rest = cursor.rest();
        let end = label_end(rest, "|").ok_or(ErrorKind::UnclosedLabel)?;
        label = Some(clean_label(&rest[..end]));
        cursor.at += end + 1;
    }
    Ok(Link {
        label: label.filter(|l| !l.is_empty()),
        stroke: stroke(run),
        arrow: arrow || bidirectional,
    })
}
