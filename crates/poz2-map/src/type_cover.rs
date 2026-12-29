//! The ground types a scenario paints (`.sgb` `SCEN/GEWD/SMEG/WRLD/WLDI/TCVR`): red, yellow
//! and green cover, water, ice, snow and mud, one byte a metre.

/// What stands painted on every metre of the playable rect, rows from engine `-Z` to `+Z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeCoverGrid {
    pub cols: usize,
    pub rows: usize,
    /// Each byte is the place of its type among the `attrib/type_cover/*` blueprints by name.
    pub cells: Vec<u8>,
}

/// How many cover types the scenario behind a `TCVR` body was painted with.
pub fn type_count(data: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

/// Read the body of a `TCVR` chunk: `u32` count of cover types, then two grids, each
/// `u32 columns, u32 rows` and one byte a cell with row 0 at relic `-Z`, as in `HFLD`. The
/// first grid is the ground units stand on; the second has what lies under it (the water
/// under a bridge, the mud under cleared snow), and nothing reads it.
pub fn read_type_cover(data: &[u8]) -> Option<TypeCoverGrid> {
    let number =
        |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize);
    let (cols, rows) = (number(4)?, number(8)?);
    let count = cols.checked_mul(rows).filter(|&n| n > 0)?;
    let mut cells = data.get(12..12usize.checked_add(count)?)?.to_vec();
    crate::relic_rows_to_engine(&mut cells, cols);
    Some(TypeCoverGrid { cols, rows, cells })
}
