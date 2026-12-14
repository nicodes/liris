use super::{Address, Error, Range, Scalar};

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
    Unary(Operator, Box<Expr>),
    Binary(Operator, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

pub(super) fn parse(source: &str) -> Result<Expr, String> {
    let mut parser = Parser::new(source)?;
    let expr = parser.expression(0, 0)?;
    if parser.token != Token::End {
        return Err(parser.error("unexpected trailing formula token"));
    }
    Ok(expr)
}

struct Parser<'a> {
    source: &'a str,
    bytes: &'a [u8],
    offset: usize,
    token: Token,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Result<Self, String> {
        let mut parser = Self {
            source,
            bytes: source.as_bytes(),
            offset: 0,
            token: Token::End,
            nodes: 0,
        };
        parser.advance()?;
        Ok(parser)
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
        Ok(std::mem::replace(&mut self.token, next))
    }

    fn scan(&mut self) -> Result<Token, String> {
        while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
            self.offset += 1;
        }
        let start = self.offset;
        let Some(ch) = self.peek() else {
            return Ok(Token::End);
        };
        self.offset += 1;
        Ok(match ch {
            b'(' => Token::Open,
            b')' => Token::Close,
            b',' => Token::Comma,
            b':' => Token::Colon,
            b'#' => Token::Hash,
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
            b'"' => Token::Text(self.quoted()?),
            b'0'..=b'9' | b'.' => Token::Number(self.number(start)?),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => {
                while self.peek().is_some_and(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'.')
                }) {
                    self.offset += 1;
                }
                Token::Word(self.source[start..self.offset].to_ascii_uppercase())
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

    fn quoted(&mut self) -> Result<String, String> {
        let mut value = String::new();
        loop {
            let start = self.offset;
            let length = self.bytes[start..]
                .iter()
                .position(|&byte| byte == b'"')
                .ok_or_else(|| self.error("unterminated formula string"))?;
            self.offset += length;
            value.push_str(&self.source[start..self.offset]);
            self.offset += 1;
            if self.peek() != Some(b'"') {
                return Ok(value);
            }
            self.offset += 1;
            value.push('"');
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
        Ok(match self.advance()? {
            Token::Number(number) if number.is_finite() => Expr::Scalar(Scalar::Number(number)),
            Token::Number(_) => Expr::Error(Error::Number),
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
                Expr::Call(word, args)
            }
            Token::Word(word) if word == "TRUE" || word == "FALSE" => {
                Expr::Scalar(Scalar::Bool(word == "TRUE"))
            }
            Token::Word(word) if reference_like(&word) => {
                let start = Address::parse(&word);
                if self.token == Token::Colon {
                    self.advance()?;
                    let Token::Word(end) = self.advance()? else {
                        return Err(self.error("expected a cell address after :"));
                    };
                    if !reference_like(&end) {
                        return Err(self.error("expected a cell address after :"));
                    }
                    match (start, Address::parse(&end)) {
                        (Ok(a), Ok(b)) => Expr::Range(Range::new(a, b)),
                        _ => Expr::Error(Error::Reference),
                    }
                } else if self.token == Token::Hash {
                    self.advance()?;
                    start.map_or(Expr::Error(Error::Reference), Expr::Spill)
                } else {
                    start.map_or(Expr::Error(Error::Reference), Expr::Cell)
                }
            }
            Token::Word(_) => Expr::Error(Error::Name),
            _ => return Err(self.error("expected a number, string, cell reference or expression")),
        })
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
