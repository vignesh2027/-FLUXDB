//! FluxQL parser — converts tokens into a `SelectStatement` AST.

use crate::error::{FluxError, FluxResult};
use crate::query::ast::*;
use crate::query::lexer::{Lexer, Token};

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    pub fn parse(input: &str) -> FluxResult<SelectStatement> {
        let mut lex = Lexer::new(input);
        let tokens = lex.tokenize();
        let mut parser = Self::new(tokens);
        parser.parse_select()
    }

    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }

    fn advance(&mut self) -> &Token {
        let t = self.tokens.get(self.pos).unwrap_or(&Token::Eof);
        if self.pos < self.tokens.len() { self.pos += 1; }
        t
    }

    fn expect(&mut self, expected: &Token) -> FluxResult<()> {
        let tok = self.advance().clone();
        if &tok == expected { Ok(()) }
        else {
            Err(FluxError::ParseError {
                pos: self.pos,
                msg: format!("expected {expected:?}, got {tok:?}"),
            })
        }
    }

    fn parse_select(&mut self) -> FluxResult<SelectStatement> {
        self.expect(&Token::Select)?;

        let fields = self.parse_select_fields()?;

        self.expect(&Token::From)?;
        let from = self.parse_from()?;

        let where_clause = if self.peek() == &Token::Where {
            self.advance();
            Some(self.parse_where()?)
        } else { None };

        let mut group_by = Vec::new();
        if self.peek() == &Token::Group {
            self.advance();
            self.expect(&Token::By)?;
            group_by = self.parse_ident_list();
        }

        let every = if matches!(self.peek(), Token::Every) {
            self.advance();
            match self.advance().clone() {
                Token::DurationLit(ns) => Some(ns),
                Token::IntLit(n)       => Some(n),
                tok => return Err(FluxError::ParseError {
                    pos: self.pos,
                    msg: format!("expected duration after EVERY, got {tok:?}"),
                }),
            }
        } else { None };

        let mut order_desc = false;
        if self.peek() == &Token::Order {
            self.advance();
            self.expect(&Token::By)?;
            // consume "time" ident if present
            if matches!(self.peek(), Token::Ident(_)) { self.advance(); }
            if self.peek() == &Token::Desc { self.advance(); order_desc = true; }
            else if self.peek() == &Token::Asc { self.advance(); }
        }

        let limit = if self.peek() == &Token::Limit {
            self.advance();
            match self.advance().clone() {
                Token::IntLit(n) => Some(n as usize),
                _ => None,
            }
        } else { None };

        let offset = if self.peek() == &Token::Offset {
            self.advance();
            match self.advance().clone() {
                Token::IntLit(n) => Some(n as usize),
                _ => None,
            }
        } else { None };

        Ok(SelectStatement { fields, from, where_clause, group_by, every, order_desc, limit, offset })
    }

    fn parse_select_fields(&mut self) -> FluxResult<Vec<SelectField>> {
        let mut fields = Vec::new();
        loop {
            let f = self.parse_one_field()?;
            fields.push(f);
            if self.peek() == &Token::Comma { self.advance(); } else { break; }
        }
        Ok(fields)
    }

    fn parse_one_field(&mut self) -> FluxResult<SelectField> {
        match self.peek().clone() {
            Token::Star => { self.advance(); Ok(SelectField::Wildcard) }
            Token::Ident(name) => {
                let name = name.clone();
                self.advance();
                // Could be aggregate: avg(field)
                if self.peek() == &Token::LParen {
                    let func = Self::ident_to_agg(&name, None)?;
                    self.advance(); // (
                    let field = match self.advance().clone() {
                        Token::Ident(f) => f,
                        Token::Star => "*".into(),
                        tok => return Err(FluxError::ParseError {
                            pos: self.pos,
                            msg: format!("expected field name, got {tok:?}"),
                        }),
                    };
                    self.expect(&Token::RParen)?;
                    let alias = self.try_parse_alias();
                    Ok(SelectField::Aggregate { func, field, alias })
                } else {
                    Ok(SelectField::Field(name))
                }
            }
            tok => Err(FluxError::ParseError {
                pos: self.pos,
                msg: format!("unexpected token in SELECT: {tok:?}"),
            })
        }
    }

    fn try_parse_alias(&mut self) -> Option<String> {
        if let Token::Ident(a) = self.peek().clone() {
            if a.to_uppercase() == "AS" {
                self.advance();
                if let Token::Ident(alias) = self.advance().clone() {
                    return Some(alias);
                }
            }
        }
        None
    }

    fn parse_from(&mut self) -> FluxResult<Vec<String>> {
        let mut names = Vec::new();
        loop {
            match self.advance().clone() {
                Token::Ident(s) => names.push(s),
                tok => return Err(FluxError::ParseError {
                    pos: self.pos,
                    msg: format!("expected series name, got {tok:?}"),
                }),
            }
            if self.peek() == &Token::Comma { self.advance(); } else { break; }
        }
        Ok(names)
    }

    fn parse_where(&mut self) -> FluxResult<WhereExpr> {
        let left = self.parse_where_atom()?;
        if self.peek() == &Token::And {
            self.advance();
            let right = self.parse_where()?;
            return Ok(WhereExpr::And(Box::new(left), Box::new(right)));
        }
        if self.peek() == &Token::Or {
            self.advance();
            let right = self.parse_where()?;
            return Ok(WhereExpr::Or(Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    fn parse_where_atom(&mut self) -> FluxResult<WhereExpr> {
        match self.peek().clone() {
            Token::Ident(name) if name.to_lowercase() == "time" => {
                self.advance();
                self.parse_time_predicate()
            }
            Token::Ident(tag) => {
                let tag = tag.clone();
                self.advance();
                match self.advance().clone() {
                    Token::Eq => {
                        let val = self.parse_string_or_ident()?;
                        Ok(WhereExpr::TagEq(tag, val))
                    }
                    Token::Neq => {
                        let val = self.parse_string_or_ident()?;
                        Ok(WhereExpr::TagNeq(tag, val))
                    }
                    tok => Err(FluxError::ParseError {
                        pos: self.pos,
                        msg: format!("expected = or != after tag name, got {tok:?}"),
                    }),
                }
            }
            tok => Err(FluxError::ParseError {
                pos: self.pos,
                msg: format!("unexpected WHERE atom: {tok:?}"),
            }),
        }
    }

    fn parse_time_predicate(&mut self) -> FluxResult<WhereExpr> {
        match self.advance().clone() {
            Token::Gt  => Ok(WhereExpr::TimeGt(self.parse_time_expr()?)),
            Token::Gte => Ok(WhereExpr::TimeGte(self.parse_time_expr()?)),
            Token::Lt  => Ok(WhereExpr::TimeLt(self.parse_time_expr()?)),
            Token::Lte => Ok(WhereExpr::TimeLte(self.parse_time_expr()?)),
            Token::Between => {
                let lo = self.parse_time_expr()?;
                self.expect(&Token::And)?;
                let hi = self.parse_time_expr()?;
                Ok(WhereExpr::TimeBetween(lo, hi))
            }
            tok => Err(FluxError::ParseError {
                pos: self.pos,
                msg: format!("expected time comparator, got {tok:?}"),
            }),
        }
    }

    fn parse_time_expr(&mut self) -> FluxResult<TimeExpr> {
        match self.peek().clone() {
            Token::Now => {
                self.advance();
                self.expect(&Token::LParen)?;
                self.expect(&Token::RParen)?;
                if self.peek() == &Token::Minus {
                    self.advance();
                    let dur = match self.advance().clone() {
                        Token::DurationLit(ns) => ns,
                        Token::IntLit(n) => n,
                        tok => return Err(FluxError::ParseError {
                            pos: self.pos,
                            msg: format!("expected duration, got {tok:?}"),
                        }),
                    };
                    Ok(TimeExpr::NowMinus(dur))
                } else {
                    Ok(TimeExpr::NowMinus(0))
                }
            }
            Token::IntLit(n) => { let n = n; self.advance(); Ok(TimeExpr::Absolute(n)) }
            Token::StringLit(s) => {
                let s = s.clone();
                self.advance();
                // Parse ISO-8601 or unix nanoseconds
                if let Ok(ts) = s.parse::<i64>() {
                    return Ok(TimeExpr::Absolute(ts));
                }
                // Try chrono RFC3339
                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&s) {
                    let ns = dt.timestamp_nanos_opt().unwrap_or(0);
                    return Ok(TimeExpr::Absolute(ns));
                }
                Err(FluxError::ParseError { pos: self.pos, msg: format!("cannot parse time: {s}") })
            }
            tok => Err(FluxError::ParseError {
                pos: self.pos,
                msg: format!("expected time expression, got {tok:?}"),
            }),
        }
    }

    fn parse_string_or_ident(&mut self) -> FluxResult<String> {
        match self.advance().clone() {
            Token::StringLit(s) | Token::Ident(s) => Ok(s),
            tok => Err(FluxError::ParseError { pos: self.pos, msg: format!("expected string, got {tok:?}") }),
        }
    }

    fn parse_ident_list(&mut self) -> Vec<String> {
        let mut list = Vec::new();
        loop {
            if let Token::Ident(s) = self.peek().clone() {
                list.push(s);
                self.advance();
                if self.peek() == &Token::Comma { self.advance(); } else { break; }
            } else { break; }
        }
        list
    }

    fn ident_to_agg(name: &str, _arg: Option<f64>) -> FluxResult<AggregateFunc> {
        match name.to_lowercase().as_str() {
            "avg"  | "mean"  => Ok(AggregateFunc::Avg),
            "sum"            => Ok(AggregateFunc::Sum),
            "min"            => Ok(AggregateFunc::Min),
            "max"            => Ok(AggregateFunc::Max),
            "count"          => Ok(AggregateFunc::Count),
            "first"          => Ok(AggregateFunc::First),
            "last"           => Ok(AggregateFunc::Last),
            "stddev"         => Ok(AggregateFunc::Stddev),
            "percentile"     => Ok(AggregateFunc::Percentile(99.0)),
            n => Err(FluxError::UnknownAggregate { name: n.to_owned() }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_simple_select() {
        let stmt = Parser::parse("SELECT value FROM cpu WHERE time > now() - 1h").unwrap();
        assert_eq!(stmt.from, vec!["cpu"]);
        assert!(stmt.where_clause.is_some());
    }

    #[test]
    fn parse_aggregate_with_group_by_and_every() {
        let stmt = Parser::parse(
            "SELECT avg(value) FROM cpu WHERE time > now() - 24h GROUP BY host EVERY 5m"
        ).unwrap();
        assert!(matches!(stmt.fields[0], SelectField::Aggregate { func: AggregateFunc::Avg, .. }));
        assert_eq!(stmt.group_by, vec!["host"]);
        assert!(stmt.every.is_some());
    }

    #[test]
    fn parse_limit_offset() {
        let stmt = Parser::parse("SELECT value FROM cpu LIMIT 100 OFFSET 50").unwrap();
        assert_eq!(stmt.limit, Some(100));
        assert_eq!(stmt.offset, Some(50));
    }

    #[test]
    fn unknown_aggregate_errors() {
        assert!(Parser::parse("SELECT foobar(v) FROM cpu").is_err());
    }
}
