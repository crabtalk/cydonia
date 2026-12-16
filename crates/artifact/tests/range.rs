use cydonia_artifact::table::Range;

#[test]
fn ranges_read_and_write_as_a_spreadsheet_names_them() {
    for written in ["B7", "B2:D10", "C:C", "B:D", "3:3", "2:5", "AA1:AB2"] {
        assert_eq!(written.parse::<Range>().unwrap().to_string(), written);
    }
    assert_eq!(
        "d10:b2".parse::<Range>().unwrap(),
        Range {
            columns: Some((1, 3)),
            rows: Some((1, 9)),
        }
    );
    assert_eq!(
        "C:C".parse::<Range>().unwrap(),
        Range {
            columns: Some((2, 2)),
            rows: None,
        }
    );
    for refused in ["", "B", "7", "B0", "B2:D", "B:3", "B-2", "A1:B2:C3"] {
        assert!(refused.parse::<Range>().is_err(), "{refused}");
    }
    assert_eq!(Range::letter(25), "Z");
    assert_eq!(Range::letter(26), "AA");
    assert_eq!(Range::letter(701), "ZZ");
}
