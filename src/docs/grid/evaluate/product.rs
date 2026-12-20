//! Streaming SUMPRODUCT over typed, bounded arrays.
use super::{
    Address, Error, Evaluation, Expr, GRID_MAX_CELLS, MAX_DEPTH, Operand, Operator, Range, Scalar,
    Sequence, binary, finite, unary,
};

const MAX_ARGUMENTS: usize = 255;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    rows: usize,
    cols: usize,
}

impl Shape {
    const CELL: Self = Self { rows: 1, cols: 1 };

    fn new(rows: usize, cols: usize) -> Result<Self, Error> {
        if rows.saturating_mul(cols) > GRID_MAX_CELLS {
            return Err(Error::Calc);
        }
        Ok(Self { rows, cols })
    }

    fn len(self) -> usize {
        self.rows * self.cols
    }

    // Arithmetic within a SUMPRODUCT argument permits singleton axes.
    // SUMPRODUCT's separate arguments still require identical shapes.
    fn broadcast(self, other: Self) -> Result<Self, Error> {
        let axis = |a: usize, b| {
            if a == b || a == 1 || b == 1 {
                Ok(a.max(b))
            } else {
                // Shared with the lookup formulas introduced in p208.
                Err(Error::NotAvailable)
            }
        };
        Self::new(axis(self.rows, other.rows)?, axis(self.cols, other.cols)?)
    }
}

struct Array {
    shape: Shape,
    source: Source,
}

enum Source {
    Value(Result<Scalar, Error>),
    Cells(usize, Range),
    Sequence(Sequence),
    Unary(Operator, Box<Array>),
    Binary(Operator, Box<Array>, Box<Array>),
}

impl Array {
    fn scalar(value: Result<Scalar, Error>) -> Self {
        Self {
            shape: Shape::CELL,
            source: Source::Value(value),
        }
    }

    fn cells(sheet: usize, range: Range) -> Result<Self, Error> {
        Ok(Self {
            shape: Shape::new(range.area() / range.cols(), range.cols())?,
            source: Source::Cells(sheet, range),
        })
    }

    fn get(
        &self,
        evaluation: &mut Evaluation<'_>,
        row: usize,
        col: usize,
        depth: usize,
    ) -> Result<Scalar, Error> {
        evaluation.work.pay(1)?;
        if depth >= MAX_DEPTH {
            return Err(Error::Calc);
        }
        let row = if self.shape.rows == 1 { 0 } else { row };
        let col = if self.shape.cols == 1 { 0 } else { col };
        match &self.source {
            Source::Value(value) => value.clone(),
            Source::Cells(sheet, range) => {
                let addr = Address::new(
                    range.start.row() + row as u32,
                    range.start.col() + col as u32,
                );
                evaluation.read_cell((*sheet, addr), depth + 1)
            }
            Source::Sequence(sequence) => Ok(sequence.value(row * self.shape.cols + col)),
            Source::Unary(op, inner) => {
                let value = inner.get(evaluation, row, col, depth + 1)?;
                unary(*op, value, evaluation.work)
            }
            Source::Binary(op, a, b) => {
                let left = a.get(evaluation, row, col, depth + 1)?;
                let right = b.get(evaluation, row, col, depth + 1)?;
                binary(*op, left, right, evaluation.work)
            }
        }
    }
}

impl Evaluation<'_> {
    fn product_input(&mut self, expr: &Expr, sheet: usize, depth: usize) -> Result<Array, Error> {
        self.work.pay(1)?;
        if depth >= MAX_DEPTH {
            return Err(Error::Calc);
        }
        match expr {
            Expr::Qualified(name, reference) => {
                if let Some(&sheet) = self.names.get(name) {
                    self.product_input(reference, sheet, depth + 1)
                } else {
                    Ok(Array::scalar(Err(Error::Reference)))
                }
            }
            Expr::Cell(addr) => Array::cells(sheet, Range::new(*addr, *addr)),
            Expr::Range(range) => Array::cells(sheet, *range),
            Expr::Unary(op, value) => {
                let input = self.product_input(value, sheet, depth + 1)?;
                Ok(Array {
                    shape: input.shape,
                    source: Source::Unary(*op, Box::new(input)),
                })
            }
            Expr::Binary(op, left, right) => {
                let left = self.product_input(left, sheet, depth + 1)?;
                let right = self.product_input(right, sheet, depth + 1)?;
                Ok(Array {
                    shape: left.shape.broadcast(right.shape)?,
                    source: Source::Binary(*op, Box::new(left), Box::new(right)),
                })
            }
            _ => match self.expr(expr, sheet, depth + 1) {
                Ok(Operand::Range(sheet, range)) => Array::cells(sheet, range),
                Ok(Operand::Sequence(sequence)) => Ok(Array {
                    shape: Shape::new(sequence.rows as usize, sequence.cols as usize)?,
                    source: Source::Sequence(sequence),
                }),
                Ok(Operand::Scalar(value)) => Ok(Array::scalar(Ok(value))),
                Err(error @ (Error::Calc | Error::Circular)) => Err(error),
                Err(error) => Ok(Array::scalar(Err(error))),
            },
        }
    }

    pub(super) fn sumproduct(
        &mut self,
        args: &[Expr],
        sheet: usize,
        depth: usize,
    ) -> Result<Scalar, Error> {
        if !(1..=MAX_ARGUMENTS).contains(&args.len()) {
            return Err(Error::Value);
        }
        let arrays = args
            .iter()
            .map(|expr| self.product_input(expr, sheet, depth))
            .collect::<Result<Vec<_>, _>>()?;
        let shape = arrays[0].shape;
        if arrays.iter().any(|array| array.shape != shape) {
            return Err(Error::Value);
        }
        self.work.pay(shape.len().saturating_mul(arrays.len()))?;
        let mut total = 0.0;
        for row in 0..shape.rows {
            for col in 0..shape.cols {
                let mut product = 1.0;
                let mut numeric = true;
                for array in &arrays {
                    // Read all factors even after zero or overflow. An input
                    // error is still visible, and blanks/Boolean/text arrays
                    // contribute zero independently of arithmetic overflow.
                    match array.get(self, row, col, depth)? {
                        Scalar::Number(number) => product *= number,
                        Scalar::Text(_) if shape == Shape::CELL => return Err(Error::Value),
                        Scalar::Text(_) | Scalar::Bool(_) | Scalar::Empty => numeric = false,
                    }
                }
                if numeric {
                    total += product;
                }
            }
        }
        finite(total)
    }
}

#[cfg(test)]
mod tests {
    use crate::Document;
    use serde_json::{Value, json};

    fn result(doc: &Document, addr: &str) -> Value {
        let inspect = doc.inspect();
        let cell = &inspect["docs"]["sheets"][0]["cells"][addr];
        cell.get("error").unwrap_or(&cell["value"]).clone()
    }

    fn check(doc: &Document, tests: &[(&str, Value)]) {
        let model = doc.inspect();
        let cells = &model["docs"]["sheets"][0]["cells"];
        for (index, (input, expected)) in tests.iter().enumerate() {
            let addr = format!("H{}", index + 1);
            let row = &cells[&addr];
            let actual = row.get("error").unwrap_or(&row["value"]);
            if let Some(number) = expected.as_f64() {
                assert_eq!(actual.as_f64(), Some(number), "{input}");
            } else {
                assert_eq!(actual, expected, "{input}");
            }
            assert_eq!(row["input"], *input);
        }
    }

    #[test]
    fn typed_factors_shape_errors_and_operators_round_trip() {
        let mut doc = Document::new(32, 32).unwrap();
        let tests = [
            ("=SUMPRODUCT(A1:A8,B1:B8)", json!(22)),
            ("=SUMPRODUCT(A1:A8)", json!(5)),
            ("=SUMPRODUCT(A1:A2,B1:B3)", json!("#VALUE!")),
            ("=SUMPRODUCT(A1:A2,A1:B1)", json!("#VALUE!")),
            ("=SUMPRODUCT(A1:A2,2)", json!("#VALUE!")),
            ("=SUMPRODUCT(2,3)", json!(6)),
            ("=SUMPRODUCT(TRUE,3)", json!(0)),
            (r#"=SUMPRODUCT(A3:A3,"7")"#, json!("#VALUE!")),
            ("=SUMPRODUCT(A4,3)", json!(0)),
            ("=SUMPRODUCT(A9,B9)", json!("#DIV/0!")),
            ("=SUMPRODUCT(A1:A2,1/0)", json!("#VALUE!")),
            ("=SUMPRODUCT(SEQUENCE(2,2),SEQUENCE(2,2,2,2))", json!(60)),
            ("=SUMPRODUCT(C15#,D15#)", json!(38)),
            ("=SUMPRODUCT(C15:C17,D15:D17)", json!(38)),
            ("=SUMPRODUCT(A1:A4*B1:B4)", json!(90)),
            ("=SUMPRODUCT((A1:A4>0)*B1:B4)", json!(25)),
            ("=SUMPRODUCT(--(A1:A4>0))", json!(3)),
            ("=SUMPRODUCT(A1:A3*B1:C1)", json!(90)),
            ("=SUMPRODUCT(A1:A3*A1:A2)", json!("#N/A")),
            ("=SUMPRODUCT(0,1E200,1E200)", json!(0)),
            ("=SUMPRODUCT(1E200,1E200,0)", json!("#NUM!")),
            ("=SUMPRODUCT(1E200,1E200,TRUE)", json!(0)),
            ("=SUMPRODUCT(1E200,1E200,1/0)", json!("#DIV/0!")),
            ("=SUMPRODUCT(1E200*1E200)", json!("#NUM!")),
        ];
        let rows = json!([
            [2, 5, 4],
            [true, 10, null],
            ["=\"7\"", 10, null],
            [null, 10, null],
            ["=\"\"", 10, null],
            ["café", 10, null],
            [false, 10, null],
            [3, 4, null],
            [0, "=1/0", null],
        ]);
        doc.edit(&[
            json!({"op":"add_sheet","id":"main","name":"Summary"}),
            json!({"op":"set_range","sheet":"main","start":"A1","values":rows}),
            json!({"op":"set_range","sheet":"main","start":"C15","values":[["=SEQUENCE(3)","=SEQUENCE(3,1,5,1)"]]}),
            json!({"op":"set_range","sheet":"main","start":"H1","values":tests.iter().map(|(input, _)|[input]).collect::<Vec<_>>()}),
        ]).unwrap();
        check(&doc, &tests);
        let mut reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        check(&reopened, &tests);
        reopened
            .edit(&[json!({"op":"set_cell","sheet":"sheet-1","cell":"A1","input":"4"})])
            .unwrap();
        assert_eq!(result(&reopened, "H1").as_f64(), Some(32.0));
    }

    #[test]
    fn qualified_spills_and_array_bounds() {
        let mut doc = Document::new(32, 32).unwrap();
        let tests = [
            ("=SUMPRODUCT('Cost data'!$A$1#,B1:B3)", json!(38)),
            ("=SUMPRODUCT('Cost data'!A2,3)", json!(6)),
            ("=SUMPRODUCT('Cost data'!C1#)", json!("#REF!")),
            ("=SUMPRODUCT(A1:A16385)", json!("#CALC!")),
            (
                "=SUMPRODUCT(SEQUENCE(130)*SEQUENCE(1,130))",
                json!("#CALC!"),
            ),
            ("=SUMPRODUCT(A1:A2,H6:H7)", json!("#CIRC!")),
            ("=SUMPRODUCT()", json!("#VALUE!")),
        ];
        doc.edit(&[
            json!({"op":"add_sheet","id":"main","name":"Summary"}),
            json!({"op":"add_sheet","id":"cost","name":"Cost data"}),
            json!({"op":"set_range","sheet":"cost","start":"A1","values":[["=SEQUENCE(3)",null,"=SEQUENCE(2)"],[null,null,9]]}),
            json!({"op":"set_range","sheet":"main","start":"A1","values":[[0,5],[1,6],[2,7]]}),
            json!({"op":"set_range","sheet":"main","start":"H1","values":tests.iter().map(|(input, _)|[input]).collect::<Vec<_>>()}),
        ]).unwrap();
        check(&doc, &tests);

        let args = vec!["1"; 255].join(",");
        doc.edit(&[
            json!({"op":"set_cell","sheet":"main","cell":"H8","input":format!("=SUMPRODUCT({args})")}),
            json!({"op":"set_cell","sheet":"main","cell":"H9","input":format!("=SUMPRODUCT({args},1)")}),
        ]).unwrap();
        assert_eq!(result(&doc, "H8").as_f64(), Some(1.0));
        assert_eq!(result(&doc, "H9"), "#VALUE!");
    }
}
