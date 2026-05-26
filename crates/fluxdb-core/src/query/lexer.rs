//! FluxQL tokenizer.

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    // Keywords
    Select, From, Where, Group, By, Every, Order, Asc, Desc,
    Limit, Offset, Between, And, Or, Not,
    // Functions / time
    Now,
    // Literals
    Ident(String),
    StringLit(String),
    IntLit(i64),
    FloatLit(f64),
    // Duration suffix already resolved to nanoseconds
    DurationLit(i64),
    // Operators
    Star, Comma, Dot, LParen, RParen,
    Gt, Gte, Lt, Lte, Eq, Neq, Minus, Plus,
    // End
    Eof,
}

#[derive(Debug, Clone)]
pub struct Lexer {
    input: Vec<char>,
    pos: usize,
}

impl Lexer {
    pub fn new(input: &str) -> Self {
        Self { input: input.chars().collect(), pos: 0 }
    }

    pub fn tokenize(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        loop {
            let tok = self.next_token();
            let done = tok == Token::Eof;
            tokens.push(tok);
            if done { break; }
        }
        tokens
    }

    fn peek(&self) -> Option<char> { self.input.get(self.pos).copied() }
    fn advance(&mut self) -> Option<char> {
        let c = self.input.get(self.pos).copied();
        if c.is_some() { self.pos += 1; }
        c
    }

    fn next_token(&mut self) -> Token {
        // Skip whitespace
        while self.peek().map(|c| c.is_whitespace()).unwrap_or(false) {
            self.advance();
        }
        match self.peek() {
            None => Token::Eof,
            Some(c) => match c {
                '*' => { self.advance(); Token::Star }
                ',' => { self.advance(); Token::Comma }
                '.' => { self.advance(); Token::Dot }
                '(' => { self.advance(); Token::LParen }
                ')' => { self.advance(); Token::RParen }
                '+' => { self.advance(); Token::Plus }
                '-' => { self.advance(); Token::Minus }
                '>' => { self.advance();
                    if self.peek() == Some('=') { self.advance(); Token::Gte }
                    else { Token::Gt }
                }
                '<' => { self.advance();
                    if self.peek() == Some('=') { self.advance(); Token::Lte }
                    else { Token::Lt }
                }
                '!' => { self.advance();
                    if self.peek() == Some('=') { self.advance(); Token::Neq }
                    else { Token::Eof } // best-effort
                }
                '=' => { self.advance(); Token::Eq }
                '\'' | '"' => self.read_string(),
                c if c.is_ascii_digit() => self.read_number(),
                c if c.is_alphabetic() || c == '_' => self.read_ident_or_keyword(),
                _ => { self.advance(); self.next_token() }
            }
        }
    }

    fn read_string(&mut self) -> Token {
        let quote = self.advance().unwrap();
        let mut s = String::new();
        loop {
            match self.advance() {
                None | Some('\n') => break,
                Some(c) if c == quote => break,
                Some(c) => s.push(c),
            }
        }
        Token::StringLit(s)
    }

    fn read_number(&mut self) -> Token {
        let mut s = String::new();
        while self.peek().map(|c| c.is_ascii_digit() || c == '.').unwrap_or(false) {
            s.push(self.advance().unwrap());
        }
        // Check for duration suffix: ns, us, ms, s, m, h, d
        let suffix = self.read_duration_suffix();
        if let Some(multiplier) = suffix {
            let base: i64 = s.parse().unwrap_or(0);
            return Token::DurationLit(base * multiplier);
        }
        if s.contains('.') {
            Token::FloatLit(s.parse().unwrap_or(0.0))
        } else {
            Token::IntLit(s.parse().unwrap_or(0))
        }
    }

    fn read_duration_suffix(&mut self) -> Option<i64> {
        use crate::types::ts::*;
        match self.peek()? {
            'n' => {
                self.advance();
                if self.peek() == Some('s') { self.advance(); Some(1) } else { None }
            }
            'u' => {
                self.advance();
                if self.peek() == Some('s') { self.advance(); Some(NANOS_PER_MICRO) } else { None }
            }
            'm' => {
                self.advance();
                match self.peek() {
                    Some('s') => { self.advance(); Some(NANOS_PER_MILLI) }
                    _ => Some(NANOS_PER_MIN),
                }
            }
            's' => { self.advance(); Some(NANOS_PER_SEC) }
            'h' => { self.advance(); Some(NANOS_PER_HOUR) }
            'd' => { self.advance(); Some(NANOS_PER_DAY) }
            _ => None,
        }
    }

    fn read_ident_or_keyword(&mut self) -> Token {
        let mut s = String::new();
        while self.peek().map(|c| c.is_alphanumeric() || c == '_').unwrap_or(false) {
            s.push(self.advance().unwrap());
        }
        match s.to_uppercase().as_str() {
            "SELECT"  => Token::Select,
            "FROM"    => Token::From,
            "WHERE"   => Token::Where,
            "GROUP"   => Token::Group,
            "BY"      => Token::By,
            "EVERY"   => Token::Every,
            "ORDER"   => Token::Order,
            "ASC"     => Token::Asc,
            "DESC"    => Token::Desc,
            "LIMIT"   => Token::Limit,
            "OFFSET"  => Token::Offset,
            "BETWEEN" => Token::Between,
            "AND"     => Token::And,
            "OR"      => Token::Or,
            "NOT"     => Token::Not,
            "NOW"     => Token::Now,
            _         => Token::Ident(s),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_basic_select() {
        let mut lex = Lexer::new("SELECT avg(value) FROM cpu WHERE time > now() - 1h");
        let toks = lex.tokenize();
        assert!(toks.contains(&Token::Select));
        assert!(toks.contains(&Token::From));
        assert!(toks.contains(&Token::Where));
        assert!(toks.iter().any(|t| matches!(t, Token::DurationLit(_))));
    }

    #[test]
    fn tokenizes_duration_suffixes() {
        let tests = [("1ns", 1), ("1us", 1_000), ("1ms", 1_000_000),
                     ("1s", 1_000_000_000), ("1m", 60_000_000_000i64),
                     ("1h", 3_600_000_000_000i64), ("1d", 86_400_000_000_000i64)];
        for (src, expected) in tests {
            let mut lex = Lexer::new(src);
            let toks = lex.tokenize();
            assert_eq!(toks[0], Token::DurationLit(expected), "failed for {src}");
        }
    }
}
