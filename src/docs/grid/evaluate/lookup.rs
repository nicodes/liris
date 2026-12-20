//! Scalar selection and exact search over bounded workbook ranges.
use super::{
    Error, Evaluation, Expr, Operand, Scalar, Work,
    criteria::{self, Token},
    ranges::RangeInput,
};

impl Evaluation<'_> {
    pub(super) fn lookup(
        &mut self,
        name: &str,
        args: &[Expr],
        sheet: usize,
        depth: usize,
    ) -> Result<Scalar, Error> {
        match (name, args) {
            ("INDEX", [array, row, column @ ..]) if column.len() <= 1 => {
                let array = self.range_input(array, sheet, depth)?;
                let (rows, columns) = array.dimensions();
                let position = self.lookup_number(row, sheet, depth)?;
                let (row, column) = if let Some(column) = column.first() {
                    (position, self.lookup_number(column, sheet, depth)?)
                } else if rows == 1 {
                    (1.0, position)
                } else if columns == 1 {
                    (position, 1.0)
                } else {
                    return Err(Error::Reference);
                };
                if row < 1.0 || column < 1.0 {
                    return Err(Error::Value);
                }
                let (row, column) = (row as usize - 1, column as usize - 1);
                if row >= rows || column >= columns {
                    return Err(Error::Reference);
                }
                array.read(self, row * columns + column, depth).map(output)
            }
            ("MATCH", [value, array, mode]) => {
                if self.lookup_number(mode, sheet, depth)? != 0.0 {
                    return Err(Error::Value);
                }
                let needle =
                    Needle::new(self.lookup_scalar(value, sheet, depth)?, true, self.work)?;
                let array = self.range_input(array, sheet, depth)?;
                let (rows, columns) = array.dimensions();
                if rows != 1 && columns != 1 {
                    return Err(Error::NotAvailable);
                }
                self.exact_position(&needle, &array, false, depth)?
                    .map(|position| Scalar::Number((position + 1) as f64))
                    .ok_or(Error::NotAvailable)
            }
            ("XLOOKUP", [value, array, results, options @ ..]) if options.len() <= 3 => {
                let needle =
                    Needle::new(self.lookup_scalar(value, sheet, depth)?, false, self.work)?;
                let array = self.range_input(array, sheet, depth)?;
                let results = self.range_input(results, sheet, depth)?;
                if array.dimensions() != results.dimensions() {
                    return Err(Error::Value);
                }
                if let Some(mode) = options.get(1)
                    && self.lookup_number(mode, sheet, depth)? != 0.0
                {
                    return Err(Error::Value);
                }
                let reverse = if let Some(mode) = options.get(2) {
                    match self.lookup_number(mode, sheet, depth)? {
                        1.0 => false,
                        -1.0 => true,
                        _ => return Err(Error::Value),
                    }
                } else {
                    false
                };
                match self.exact_position(&needle, &array, reverse, depth)? {
                    Some(position) => results.read(self, position, depth).map(output),
                    None => match options.first() {
                        Some(fallback) => self.lookup_scalar(fallback, sheet, depth),
                        None => Err(Error::NotAvailable),
                    },
                }
            }
            _ => Err(Error::Value),
        }
    }

    fn lookup_scalar(&mut self, expr: &Expr, sheet: usize, depth: usize) -> Result<Scalar, Error> {
        match self.expr(expr, sheet, depth)? {
            Operand::Scalar(value) => Ok(value),
            Operand::Sequence(sequence) if sequence.rows == 1 && sequence.cols == 1 => {
                Ok(sequence.value(0))
            }
            _ => Err(Error::Value),
        }
    }

    fn lookup_number(&mut self, expr: &Expr, sheet: usize, depth: usize) -> Result<f64, Error> {
        let scalar = self.lookup_scalar(expr, sheet, depth)?;
        self.work.pay(scalar.conversion_cost())?;
        scalar.number()
    }

    fn exact_position(
        &mut self,
        needle: &Needle,
        array: &RangeInput,
        reverse: bool,
        depth: usize,
    ) -> Result<Option<usize>, Error> {
        let (rows, columns) = array.dimensions();
        if rows != 1 && columns != 1 {
            return Err(Error::Value);
        }
        let len = rows * columns;
        self.work.pay(len)?;
        for offset in 0..len {
            let index = if reverse { len - 1 - offset } else { offset };
            match array.read(self, index, depth) {
                Ok(cell) if needle.matches(&cell, self.work)? => return Ok(Some(index)),
                Err(error) if criteria::fatal(error) => return Err(error),
                _ => {}
            }
        }
        Ok(None)
    }
}

fn output(value: Scalar) -> Scalar {
    match value {
        Scalar::Empty => Scalar::Number(0.0),
        other => other,
    }
}

enum Needle {
    Scalar(Scalar),
    Folded(String),
    Pattern(Vec<Token>),
}

impl Needle {
    fn new(value: Scalar, wildcards: bool, work: &mut Work) -> Result<Self, Error> {
        if let Scalar::Text(text) = value {
            work.pay(text.len())?;
            if wildcards && text.contains(['*', '?', '~']) {
                Ok(Self::Pattern(criteria::tokens(&text)))
            } else {
                Ok(Self::Folded(text.to_lowercase()))
            }
        } else {
            Ok(Self::Scalar(value))
        }
    }

    fn matches(&self, actual: &Scalar, work: &mut Work) -> Result<bool, Error> {
        Ok(match (self, actual) {
            (Self::Scalar(Scalar::Number(expected)), Scalar::Number(actual)) => expected == actual,
            (Self::Scalar(Scalar::Bool(expected)), Scalar::Bool(actual)) => expected == actual,
            (Self::Folded(expected), Scalar::Text(actual)) => {
                work.pay(actual.len().saturating_add(expected.len()))?;
                *expected == actual.to_lowercase()
            }
            (Self::Pattern(expected), Scalar::Text(actual)) => {
                work.pay(actual.len())?;
                criteria::wildcard(expected, actual, work)?
            }
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::Document;
    use serde_json::{Value, json};

    fn computed(inspect: &Value, row: usize) -> &Value {
        let cell = &inspect["docs"]["sheets"][0]["cells"][format!("E{row}")];
        cell.get("error").unwrap_or(&cell["value"])
    }

    #[test]
    fn exact_lookup_selects_typed_values_and_round_trips_through_xlsx() {
        let mut doc = Document::new(32, 32).unwrap();
        let cases = [
            ("=XLOOKUP(\"CAFÉ\",A1:A10,B1:B10)", json!(10)),
            ("=XLOOKUP(\"CAFÉ\",A1:A10,B1:B10,0,0,-1)", json!(20)),
            ("=XLOOKUP(1+1,A1:A10,B1:B10)", json!(30)),
            ("=XLOOKUP(\"2\",A1:A10,B1:B10)", json!(40)),
            ("=XLOOKUP(FALSE,A1:A10,B1:B10)", json!(50)),
            ("=XLOOKUP(\"a?b\",A1:A10,B1:B10,\"miss\")", json!("miss")),
            ("=XLOOKUP(\"absent\",A1:A10,B1:B10,SUM(7,2))", json!(9)),
            ("=XLOOKUP(\"café\",A1:A10,B1:B10,1/0)", json!(10)),
            ("=XLOOKUP(\"absent\",A1:A10,B1:B10)", json!("#N/A")),
            ("=XLOOKUP(\"empty result\",A1:A10,B1:B10)", json!(0)),
            ("=XLOOKUP(\"error result\",A1:A10,B1:B10)", json!("#DIV/0!")),
            ("=INDEX(B1:C10,MATCH(\"a~*b\",A1:A10,0),2)", json!(600)),
            ("=MATCH(\"a?b\",A1:A10,0)", json!(6)),
            ("=MATCH(\"2\",A1:A10,0)", json!(4)),
            ("=MATCH(\"missing\",A1:A10,0)", json!("#N/A")),
            ("=INDEX(B1:C1,2)", json!(100)),
            ("=INDEX(B1:C10,2.9,2.1)", json!(200)),
            ("=INDEX(B1:C10,11,2)", json!("#REF!")),
            ("=MATCH(\"\",A1:A10,0)", json!(10)),
            ("=MATCH(Z99,A1:A10,0)", json!("#N/A")),
            ("=#N/A", json!("#N/A")),
        ];
        doc.edit(&[
            json!({"op":"add_sheet","id":"main","name":"Summary"}),
            json!({"op":"set_range","sheet":"main","start":"A1","values":[
                ["café",10,100],["CAFÉ",20,200],[2,30,300],["=\"2\"",40,400],
                [false,50,500],["a*b",60,600],["=1/0",70,700],["empty result",null,800],
                ["error result","=1/0",900],["=\"\"",100,1000]
            ]}),
            json!({"op":"set_range","sheet":"main","start":"E1","values":
                cases.iter().map(|(formula, _)| [formula]).collect::<Vec<_>>()}),
        ])
        .unwrap();
        for candidate in [
            &doc,
            &Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap(),
        ] {
            let inspect = candidate.inspect();
            for (offset, (formula, expected)) in cases.iter().enumerate() {
                let actual = computed(&inspect, offset + 1);
                if let Some(number) = expected.as_f64() {
                    assert_eq!(actual.as_f64(), Some(number), "{formula}");
                } else {
                    assert_eq!(actual, expected, "{formula}");
                }
                assert_eq!(
                    inspect["docs"]["sheets"][0]["cells"][format!("E{}", offset + 1)]["input"],
                    *formula
                );
            }
        }
        doc.edit(&[json!({"op":"set_cell","sheet":"main","cell":"B1","input":"36"})])
            .unwrap();
        assert_eq!(computed(&doc.inspect(), 1).as_f64(), Some(36.0));
        assert_eq!(computed(&doc.inspect(), 2).as_f64(), Some(20.0));
    }

    #[test]
    fn qualified_spills_support_index_and_exact_search_with_bounded_refusals() {
        let mut doc = Document::new(32, 32).unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"summary","name":"Summary"}),
            json!({"op":"add_sheet","id":"stock","name":"Parts list"}),
            json!({"op":"set_range","sheet":"stock","start":"A1","values":[
                ["=SEQUENCE(3)",null,"=SEQUENCE(3,1,10,10)"]
            ]}),
            json!({"op":"set_range","sheet":"summary","start":"E1","values":[
                ["=XLOOKUP(2,'Parts list'!A1#,'Parts list'!C1#)"],
                ["=INDEX('Parts list'!C1#,3)"],
                ["=MATCH(2,'Parts list'!A1#,0)"],
                ["=MATCH(2,'Parts list'!A1#,1)"],
                ["=XLOOKUP(2,'Parts list'!A1#,'Parts list'!C1:C2,0)"],
                ["=XLOOKUP(2,'Parts list'!A1#,'Parts list'!C1#,0,1)"],
                ["=INDEX('Parts list'!C1#,0)"],
                ["=XLOOKUP(0,E8:E9,E1:E2)"],
                ["=MATCH(2,A1:A20000,0)"],
                ["=XLOOKUP(SEQUENCE(2),'Parts list'!A1#,'Parts list'!C1#)"],
            ]}),
        ])
        .unwrap();
        let inspect = doc.inspect();
        for (row, expected) in [(1, 20.), (2, 30.), (3, 2.)] {
            assert_eq!(computed(&inspect, row).as_f64(), Some(expected));
        }
        for (row, expected) in [
            (4, "#VALUE!"),
            (5, "#VALUE!"),
            (6, "#VALUE!"),
            (7, "#VALUE!"),
            (8, "#CIRC!"),
            (9, "#CALC!"),
            (10, "#VALUE!"),
        ] {
            assert_eq!(computed(&inspect, row), expected);
        }
    }
}
