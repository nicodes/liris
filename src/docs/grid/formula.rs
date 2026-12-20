use super::{Address, Error, GRID_MAX_COLUMNS, GRID_MAX_ROWS, Range, Scalar};

const MAX_NODES: usize = 512;
const MAX_PARSE_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
    Concat,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Percent,
}

#[derive(Debug, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Word(String),
    Open,
    Close,
    Comma,
    Colon,
    Bang,
    Sheet(String),
    Error(Error),
    Hash,
    Operator(Operator),
    End,
}

pub(super) enum Expr {
    Scalar(Scalar),
    Error(Error),
    Cell(Address),
    Range(Range),
    Spill(Address),
    Qualified(String, Box<Expr>),
    Unary(Operator, Box<Expr>),
    Binary(Operator, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

pub(super) fn parse(source: &str) -> Result<Expr, String> {
    Parser::new(source)?.parse()
}

pub(super) fn can_spill(expr: &Expr) -> bool {
    match expr {
        Expr::Spill(_) => true,
        Expr::Qualified(_, inner) => can_spill(inner),
        Expr::Call(name, _) if name == "SEQUENCE" => true,
        Expr::Call(name, args) if name == "IF" => args.iter().skip(1).any(can_spill),
        Expr::Call(name, args) if name == "IFERROR" => args.iter().any(can_spill),
        _ => false,
    }
}

pub(super) fn translate_references(input: &str, rows: i32, cols: i32) -> Result<String, String> {
    let source = input
        .strip_prefix('=')
        .ok_or("expected a leading = in the formula to translate")?;
    let mut parser = Parser::new(source)?;
    parser.address_spans = Some(Vec::new());
    parser.parse()?;

    let mut output = String::with_capacity(input.len());
    output.push('=');
    let mut cursor = 0;
    for (start, end) in parser.address_spans.expect("address tracking is enabled") {
        let token = &source[start..end];
        let address = Address::parse(token)?;
        let (col_anchor, unprefixed) = match token.strip_prefix('$') {
            Some(rest) => (true, rest),
            None => (false, token),
        };
        let split = unprefixed
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
        let (original_col, original_row) = unprefixed.split_at(split);
        let row_anchor = original_row.starts_with('$');
        let row = i64::from(address.row()) + if row_anchor { 0 } else { i64::from(rows) };
        let col = i64::from(address.col()) + if col_anchor { 0 } else { i64::from(cols) };
        if !(0..i64::from(GRID_MAX_ROWS)).contains(&row)
            || !(0..i64::from(GRID_MAX_COLUMNS)).contains(&col)
        {
            return Err(format!("translating {token} leaves the grid bounds"));
        }
        let translated = Address::new(row as u32, col as u32).to_string();
        let split = translated
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
        let (translated_col, translated_row) = translated.split_at(split);
        output.push_str(&source[cursor..start]);
        if col_anchor {
            output.push('$');
        }
        output.push_str(if col_anchor || cols == 0 {
            original_col
        } else {
            translated_col
        });
        output.push_str(if row_anchor || rows == 0 {
            original_row
        } else {
            translated_row
        });
        cursor = end;
    }
    output.push_str(&source[cursor..]);
    Ok(output)
}

pub(super) fn rewrite_sheet(
    input: &str,
    old: &str,
    new: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(source) = input.strip_prefix('=') else {
        return Ok(None);
    };
    let mut parser = Parser::new(source)?;
    parser.parse()?;
    let qualifier = new.map(|name| {
        if name
            .bytes()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == b'_')
            && name
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'.'))
        {
            name.to_owned()
        } else {
            format!("'{}'", name.replace('\'', "''"))
        }
    });
    let mut output = String::from("=");
    let mut cursor = 0;
    for (_, start, end, reference_end) in parser.references.into_iter().filter(|item| item.0 == old)
    {
        output.push_str(&source[cursor..start]);
        if let Some(name) = &qualifier {
            output.push_str(name);
            cursor = end;
        } else {
            output.push_str("#REF!");
            cursor = reference_end;
        }
    }
    if cursor == 0 {
        return Ok(None);
    }
    output.push_str(&source[cursor..]);
    Ok(Some(output))
}

struct Parser<'a> {
    source: &'a str,
    bytes: &'a [u8],
    offset: usize,
    token: Token,
    nodes: usize,
    token_start: usize,
    token_end: usize,
    scanned_start: usize,
    references: Vec<(String, usize, usize, usize)>,
    address_spans: Option<Vec<(usize, usize)>>,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Result<Self, String> {
        let mut parser = Self {
            source,
            bytes: source.as_bytes(),
            offset: 0,
            token: Token::End,
            nodes: 0,
            token_start: 0,
            token_end: 0,
            scanned_start: 0,
            references: Vec::new(),
            address_spans: None,
        };
        parser.advance()?;
        Ok(parser)
    }

    fn parse(&mut self) -> Result<Expr, String> {
        let expr = self.expression(0, 0)?;
        if self.token != Token::End {
            return Err(self.error("unexpected trailing formula token"));
        }
        Ok(expr)
    }

    fn record_address(&mut self, span: (usize, usize)) {
        if let Some(spans) = &mut self.address_spans {
            spans.push(span);
        }
    }

    fn error(&self, message: &str) -> String {
        format!("{message} near formula byte {}", self.offset)
    }

    fn node(&mut self) -> Result<(), String> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err("formula exceeds the expression size limit".into());
        }
        Ok(())
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.offset).copied()
    }

    fn advance(&mut self) -> Result<Token, String> {
        let next = self.scan()?;
        self.token_start = self.scanned_start;
        self.token_end = self.offset;
        Ok(std::mem::replace(&mut self.token, next))
    }

    fn scan(&mut self) -> Result<Token, String> {
        while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
            self.offset += 1;
        }
        let start = self.offset;
        self.scanned_start = start;
        let Some(ch) = self.peek() else {
            return Ok(Token::End);
        };
        self.offset += 1;
        Ok(match ch {
            b'(' => Token::Open,
            b')' => Token::Close,
            b',' => Token::Comma,
            b':' => Token::Colon,
            b'!' => Token::Bang,
            b'#' => {
                let tail = &self.source[start..];
                if let Some((spelling, error)) = [
                    ("#DIV/0!", Error::Division),
                    ("#VALUE!", Error::Value),
                    ("#REF!", Error::Reference),
                    ("#NAME?", Error::Name),
                    ("#NUM!", Error::Number),
                    ("#N/A", Error::NotAvailable),
                    ("#SPILL!", Error::Spill),
                    ("#CALC!", Error::Calc),
                    ("#CIRC!", Error::Circular),
                ]
                .into_iter()
                .find(|(spelling, _)| {
                    tail.get(..spelling.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(spelling))
                }) {
                    self.offset = start + spelling.len();
                    Token::Error(error)
                } else {
                    Token::Hash
                }
            }
            b'+' => Token::Operator(Operator::Add),
            b'-' => Token::Operator(Operator::Subtract),
            b'*' => Token::Operator(Operator::Multiply),
            b'/' => Token::Operator(Operator::Divide),
            b'^' => Token::Operator(Operator::Power),
            b'&' => Token::Operator(Operator::Concat),
            b'%' => Token::Operator(Operator::Percent),
            b'=' => Token::Operator(Operator::Equal),
            b'<' if self.peek() == Some(b'=') => {
                self.offset += 1;
                Token::Operator(Operator::LessEqual)
            }
            b'<' if self.peek() == Some(b'>') => {
                self.offset += 1;
                Token::Operator(Operator::NotEqual)
            }
            b'<' => Token::Operator(Operator::Less),
            b'>' if self.peek() == Some(b'=') => {
                self.offset += 1;
                Token::Operator(Operator::GreaterEqual)
            }
            b'>' => Token::Operator(Operator::Greater),
            b'"' => Token::Text(self.quoted(b'"')?),
            b'\'' => Token::Sheet(self.quoted(b'\'')?),
            b'0'..=b'9' | b'.' => Token::Number(self.number(start)?),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' | 0x80..=0xff => {
                let mut chars = self.source[start..].chars();
                let first = chars.next().expect("token starts in source");
                if !first.is_alphabetic() && !matches!(first, '_' | '$') {
                    return Err(self.error("invalid formula token"));
                }
                self.offset = start + first.len_utf8();
                for ch in
                    chars.take_while(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$' | '.'))
                {
                    self.offset += ch.len_utf8();
                }
                Token::Word(self.source[start..self.offset].to_owned())
            }
            _ => return Err(self.error("invalid formula token")),
        })
    }

    fn digits(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.offset += 1;
        }
    }

    fn number(&mut self, start: usize) -> Result<f64, String> {
        self.digits();
        if self.bytes[start] != b'.' && self.peek() == Some(b'.') {
            self.offset += 1;
            self.digits();
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.offset += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.offset += 1;
            }
            self.digits();
        }
        self.source[start..self.offset]
            .parse()
            .map_err(|_| self.error("invalid formula number"))
    }

    fn quoted(&mut self, delimiter: u8) -> Result<String, String> {
        let mut value = String::new();
        loop {
            let start = self.offset;
            let length = self.bytes[start..]
                .iter()
                .position(|&byte| byte == delimiter)
                .ok_or_else(|| self.error("unterminated formula string"))?;
            self.offset += length;
            value.push_str(&self.source[start..self.offset]);
            self.offset += 1;
            if self.peek() != Some(delimiter) {
                return Ok(value);
            }
            self.offset += 1;
            value.push(char::from(delimiter));
        }
    }

    fn expression(&mut self, precedence: u8, depth: usize) -> Result<Expr, String> {
        if depth >= MAX_PARSE_DEPTH {
            return Err("formula exceeds the expression nesting limit".into());
        }
        self.node()?;
        let mut left = self.primary(depth + 1)?;
        while let Token::Operator(op) = self.token {
            let priority = priority(op);
            if priority < precedence {
                break;
            }
            self.node()?;
            self.advance()?;
            left = if op == Operator::Percent {
                Expr::Unary(op, Box::new(left))
            } else {
                let right = self.expression(priority + 1, depth + 1)?;
                Expr::Binary(op, Box::new(left), Box::new(right))
            };
        }
        Ok(left)
    }

    fn primary(&mut self, depth: usize) -> Result<Expr, String> {
        let (start, end) = (self.token_start, self.token_end);
        Ok(match self.advance()? {
            Token::Number(number) if number.is_finite() => Expr::Scalar(Scalar::Number(number)),
            Token::Number(_) => Expr::Error(Error::Number),
            Token::Error(error) => Expr::Error(error),
            Token::Word(name) | Token::Sheet(name) if self.token == Token::Bang => {
                self.advance()?;
                let address_span = (self.token_start, self.token_end);
                let Token::Word(cell) = self.advance()? else {
                    return Err(self.error("expected a cell reference after !"));
                };
                let (reference, reference_end) = self.reference(&cell, address_span)?;
                let name = name.trim().to_lowercase();
                self.references
                    .push((name.clone(), start, end, reference_end));
                Expr::Qualified(name, Box::new(reference))
            }
            Token::Text(text) => Expr::Scalar(Scalar::Text(text.into())),
            Token::Operator(op @ (Operator::Add | Operator::Subtract)) => {
                Expr::Unary(op, Box::new(self.expression(6, depth)?))
            }
            Token::Open => {
                let expr = self.expression(0, depth)?;
                self.expect(Token::Close, "expected closing parenthesis")?;
                expr
            }
            Token::Word(word) if self.token == Token::Open => {
                self.advance()?;
                let mut args = Vec::new();
                if self.token != Token::Close {
                    loop {
                        args.push(self.expression(0, depth)?);
                        if self.token != Token::Comma {
                            break;
                        }
                        self.advance()?;
                    }
                }
                self.expect(
                    Token::Close,
                    "expected closing parenthesis after formula arguments",
                )?;
                Expr::Call(word.to_ascii_uppercase(), args)
            }
            Token::Word(word)
                if word.eq_ignore_ascii_case("TRUE") || word.eq_ignore_ascii_case("FALSE") =>
            {
                Expr::Scalar(Scalar::Bool(word.eq_ignore_ascii_case("TRUE")))
            }
            Token::Word(word) if reference_like(&word) => self.reference(&word, (start, end))?.0,
            Token::Word(_) => Expr::Error(Error::Name),
            _ => return Err(self.error("expected a number, string, cell reference or expression")),
        })
    }

    fn reference(&mut self, word: &str, span: (usize, usize)) -> Result<(Expr, usize), String> {
        if !reference_like(word) {
            return Err(self.error("expected a cell address"));
        }
        self.record_address(span);
        let start = Address::parse(word);
        let result = match self.token {
            Token::Colon => {
                self.advance()?;
                let span = (self.token_start, self.token_end);
                let Token::Word(last) = self.advance()? else {
                    return Err(self.error("expected a cell address after :"));
                };
                if !reference_like(&last) {
                    return Err(self.error("expected a cell address after :"));
                }
                self.record_address(span);
                let range = match (start, Address::parse(&last)) {
                    (Ok(a), Ok(b)) => Expr::Range(Range::new(a, b)),
                    _ => Expr::Error(Error::Reference),
                };
                (range, span.1)
            }
            Token::Hash => {
                let end = self.token_end;
                self.advance()?;
                (
                    start.map_or(Expr::Error(Error::Reference), Expr::Spill),
                    end,
                )
            }
            _ => (
                start.map_or(Expr::Error(Error::Reference), Expr::Cell),
                span.1,
            ),
        };
        Ok(result)
    }

    fn expect(&mut self, token: Token, message: &str) -> Result<(), String> {
        if self.token == token {
            self.advance()?;
            Ok(())
        } else {
            Err(self.error(message))
        }
    }
}

fn reference_like(word: &str) -> bool {
    let word = word.strip_prefix('$').unwrap_or(word);
    let letters = word.bytes().take_while(u8::is_ascii_alphabetic).count();
    let digits = word[letters..]
        .strip_prefix('$')
        .unwrap_or(&word[letters..]);
    letters > 0 && !digits.is_empty() && digits.bytes().all(|ch| ch.is_ascii_digit())
}

fn priority(op: Operator) -> u8 {
    match op {
        Operator::Equal
        | Operator::NotEqual
        | Operator::Less
        | Operator::LessEqual
        | Operator::Greater
        | Operator::GreaterEqual => 1,
        Operator::Concat => 2,
        Operator::Add | Operator::Subtract => 3,
        Operator::Multiply | Operator::Divide => 4,
        Operator::Power => 5,
        Operator::Percent => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::translate_references;

    #[test]
    fn translates_only_relative_axes_of_cell_reference_tokens() {
        assert_eq!(
            translate_references("=SUM(A2:B2)+$A2*B$1+$A$1", 2, 1).unwrap(),
            "=SUM(B4:C4)+$A4*C$1+$A$1",
        );
        assert_eq!(
            translate_references(
                r#"=SUM('Mira''s Café'!A3 : $b4)+COUNT(A1!c$2#)+LOG10(B3)&"A1!c$2#""#,
                -2,
                1,
            )
            .unwrap(),
            r#"=SUM('Mira''s Café'!B1 : $b2)+COUNT(A1!D$2#)+LOG10(C1)&"A1!c$2#""#,
        );
        assert_eq!(
            translate_references("=$A$1 + #REF!", i32::MIN, i32::MAX).unwrap(),
            "=$A$1 + #REF!"
        );
        assert!(translate_references("=SUM(Source!A1:B2)", -1, 0).is_err());
        assert!(translate_references("=Source!IV65536#", 1, 0).is_err());
        assert!(translate_references("=A1", 0, -1).is_err());
        assert!(translate_references("=A1 A2", 1, 1).is_err());
    }
}
