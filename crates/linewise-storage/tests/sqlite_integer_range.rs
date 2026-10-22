use rusqlite::{Connection, Error};

#[test]
fn unsigned_sql_values_reject_overflow_and_negative_reads_without_truncation() {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch("CREATE TABLE unsigned_values(value INTEGER NOT NULL)")
        .unwrap();
    for value in [0_u64, i64::MAX as u64] {
        connection
            .execute("INSERT INTO unsigned_values(value) VALUES(?1)", [value])
            .unwrap();
    }
    for value in [i64::MAX as u64 + 1, u64::MAX] {
        let error = connection
            .execute("INSERT INTO unsigned_values(value) VALUES(?1)", [value])
            .unwrap_err();
        assert!(matches!(error, Error::ToSqlConversionFailure(_)));
    }
    let mut statement = connection
        .prepare("SELECT value FROM unsigned_values ORDER BY value")
        .unwrap();
    let values = statement
        .query_map([], |row| row.get::<_, u64>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(values, vec![0_u64, i64::MAX as u64]);
    assert!(matches!(
        connection.query_row("SELECT -1", [], |row| row.get::<_, u64>(0)),
        Err(Error::IntegralValueOutOfRange(0, -1))
    ));
}
