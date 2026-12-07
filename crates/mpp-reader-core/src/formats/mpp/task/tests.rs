use super::super::entity::Entity;
use super::super::fieldmap::FieldMap;
use super::super::fields::{FieldReader, RowBytes, VariableBytes};
use super::super::props::Props;
use super::super::table::VarMeta;
use super::*;

#[test]
fn unreadable_fields_do_not_prove_a_null_placeholder() {
    let map = FieldMap::for_entity(&Props::default(), Entity::Task);
    let variable_header = [0; 24];
    let variable = VarMeta::parse(&variable_header).unwrap();
    let primary = [0; 8];
    let primary_meta = [0; PRIMARY_META_ROW_WIDTH];
    let reader = FieldReader::new(
        &map,
        Entity::Task,
        RowBytes {
            primary: &primary,
            secondary: None,
            primary_meta: &primary_meta,
            secondary_meta: None,
            primary_offset: Some(100),
            secondary_offset: None,
        },
        VariableBytes {
            meta: &variable,
            data: &[],
        },
        42,
    );

    assert!(!is_null_placeholder(&reader));
    let mut diagnostics = Diagnostics::default();
    reader.report_invalid_fields(&mut diagnostics);
    assert!(diagnostics
        .finish()
        .iter()
        .any(|item| item.code == DiagnosticCode::RecordTruncated));
}

#[test]
fn mapped_boolean_uses_the_whole_short() {
    let map = FieldMap::for_entity(&Props::default(), Entity::Task);
    let variable_header = [0; 24];
    let variable = VarMeta::parse(&variable_header).unwrap();
    let primary = vec![0; map.maximum(0)];
    let mut secondary = vec![0; map.maximum(1)];
    let field = map.get("RECALC_OUTLINE_CODES").unwrap();
    let super::super::fieldmap::Storage::Fixed { offset, .. } = field.storage else {
        panic!("expected fixed Boolean field");
    };
    secondary[offset..offset + 2].copy_from_slice(&0x0100i16.to_le_bytes());
    let primary_meta = [0; PRIMARY_META_ROW_WIDTH];
    let reader = FieldReader::new(
        &map,
        Entity::Task,
        RowBytes {
            primary: &primary,
            secondary: Some(&secondary),
            primary_meta: &primary_meta,
            secondary_meta: None,
            primary_offset: Some(0),
            secondary_offset: Some(0),
        },
        VariableBytes {
            meta: &variable,
            data: &[],
        },
        42,
    );
    assert_eq!(reader.value(field), Some(Value::Flag(true)));
}

#[test]
fn outline_state_is_presence_only_and_applies_to_branches() {
    let mut parent = Task::new(1);
    parent.open = Some(true);
    let mut child = Task::new(2);
    child.parent = Some(parent.id);
    child.open = Some(true);
    let closed_parent = Task::new(3);
    let mut closed_child = Task::new(4);
    closed_child.parent = Some(closed_parent.id);
    let mut tasks = [parent, child, closed_parent, closed_child];

    apply_outline_state(&mut tasks);

    assert_eq!(tasks[0].summary, Some(true));
    assert_eq!(tasks[0].open, Some(true));
    assert_eq!(tasks[1].summary, None);
    assert_eq!(tasks[1].open, None);
    assert_eq!(tasks[2].summary, Some(true));
    assert_eq!(tasks[2].open, None);
    assert_eq!(tasks[3].summary, None);
    assert_eq!(tasks[3].open, None);
}

#[test]
fn expanded_metadata_bit_has_inverse_polarity() {
    let map = FieldMap::for_entity(&Props::default(), Entity::Task);
    let variable_header = [0; 24];
    let variable = VarMeta::parse(&variable_header).unwrap();
    let primary = vec![0; map.maximum(0)];

    for (flags, expected) in [(0x00, Some(true)), (0x02, None)] {
        let mut primary_meta = [0; PRIMARY_META_ROW_WIDTH];
        primary_meta[12] = flags;
        let reader = FieldReader::new(
            &map,
            Entity::Task,
            RowBytes {
                primary: &primary,
                secondary: None,
                primary_meta: &primary_meta,
                secondary_meta: None,
                primary_offset: Some(0),
                secondary_offset: None,
            },
            VariableBytes {
                meta: &variable,
                data: &[],
            },
            42,
        );
        let task = decode_task(
            42,
            reader,
            &Producer {
                application: "Microsoft.Project 14.0".into(),
                version: Some(14),
            },
            &crate::ReadOptions::default(),
            &mut Diagnostics::default(),
        );
        assert_eq!(task.open, expected);
    }
}

#[test]
fn extended_enumerations_and_percentages_are_validated() {
    let map = FieldMap::for_entity(&Props::default(), Entity::Task);
    assert_eq!(
        extended_unknown_value(map.get("PERCENT_COMPLETE").unwrap(), &Value::Integer(101)),
        Some("unknown enumeration value retained as a raw code")
    );
    assert_eq!(
        extended_unknown_value(map.get("TYPE").unwrap(), &Value::Integer(9)),
        Some("unknown enumeration value retained as a raw code")
    );
    assert_eq!(
        extended_unknown_value(
            map.get("COST").unwrap(),
            &Value::Cost(Cost { raw: f64::NAN })
        ),
        Some("non-finite numeric value retained by raw bit pattern")
    );
    for name in ["ACTUAL_DURATION_UNITS", "MANUAL_DURATION_UNITS"] {
        let field = map.get(name).unwrap();
        for raw in [-1, 21, 39] {
            assert_eq!(
                extended_unknown_value(field, &Value::Integer(raw)),
                None,
                "{name} raw value {raw}"
            );
        }
        assert_eq!(
            extended_unknown_value(field, &Value::Integer(0)),
            Some("unknown enumeration value retained as a raw code"),
            "{name}"
        );
    }
}

#[test]
fn base_unknown_values_emit_diagnostics() {
    let map = FieldMap::for_entity(&Props::default(), Entity::Task);
    let variable_header = [0; 24];
    let variable = VarMeta::parse(&variable_header).unwrap();
    let mut primary = vec![0; map.maximum(0)];
    let mut secondary = vec![0; map.maximum(1)];
    write_fixed(
        &map,
        "WORK",
        &f64::NAN.to_le_bytes(),
        &mut primary,
        &mut secondary,
    );
    write_fixed(
        &map,
        "PERCENT_COMPLETE",
        &101i16.to_le_bytes(),
        &mut primary,
        &mut secondary,
    );
    write_fixed(
        &map,
        "TYPE",
        &9i16.to_le_bytes(),
        &mut primary,
        &mut secondary,
    );
    write_fixed(
        &map,
        "CONSTRAINT_TYPE",
        &12i16.to_le_bytes(),
        &mut primary,
        &mut secondary,
    );
    let primary_meta = [0; PRIMARY_META_ROW_WIDTH];
    let reader = FieldReader::new(
        &map,
        Entity::Task,
        RowBytes {
            primary: &primary,
            secondary: Some(&secondary),
            primary_meta: &primary_meta,
            secondary_meta: None,
            primary_offset: Some(0),
            secondary_offset: Some(0),
        },
        VariableBytes {
            meta: &variable,
            data: &[],
        },
        42,
    );
    let mut diagnostics = Diagnostics::default();
    decode_task(
        42,
        reader,
        &Producer {
            application: "Microsoft.Project 14.0".into(),
            version: Some(14),
        },
        &crate::ReadOptions::default(),
        &mut diagnostics,
    );
    let diagnostics = diagnostics.finish();
    for name in ["WORK", "PERCENT_COMPLETE", "TYPE", "CONSTRAINT_TYPE"] {
        let key = map.get(name).unwrap().key();
        assert!(diagnostics.iter().any(|item| {
            item.code == DiagnosticCode::UnknownValue && item.field.as_ref() == Some(&key)
        }));
    }
}

fn write_fixed(map: &FieldMap, name: &str, value: &[u8], primary: &mut [u8], secondary: &mut [u8]) {
    let field = map.get(name).unwrap();
    let super::super::fieldmap::Storage::Fixed { block, offset } = field.storage else {
        panic!("expected fixed field {name}");
    };
    let record = if block == 0 { primary } else { secondary };
    record[offset..offset + value.len()].copy_from_slice(value);
}

#[test]
fn secondary_width_prefers_an_exact_fit_among_equal_row_counts() {
    let mut bytes = vec![0; 16 + 19 * 93];
    bytes[0..4].copy_from_slice(&0xFADF_ADBAu32.to_le_bytes());
    let (width, meta) = choose_secondary_meta(&bytes, 19).unwrap();
    assert_eq!(width, 93);
    assert_eq!(meta.rows.len(), 19);

    let mut bytes = vec![0; 16 + 19 * 92];
    bytes[0..4].copy_from_slice(&0xFADF_ADBAu32.to_le_bytes());
    assert_eq!(choose_secondary_meta(&bytes, 19).unwrap().0, 92);

    // 19 × 92 + 50: 92, 93 and 94 all read 19 rows and none fits exactly, so
    // the narrowest stays, not the smallest remainder (94).
    let mut bytes = vec![0; 16 + 19 * 92 + 50];
    bytes[0..4].copy_from_slice(&0xFADF_ADBAu32.to_le_bytes());
    assert_eq!(choose_secondary_meta(&bytes, 19).unwrap().0, 92);
}

#[test]
fn effort_driven_bit_moves_between_producer_generations() {
    let mut meta = [0; PRIMARY_META_ROW_WIDTH];
    assert_eq!(effort_driven(&meta, 14), Some(false));
    assert_eq!(effort_driven(&meta, 16), Some(false));
    meta[11] = 0x10;
    assert_eq!(effort_driven(&meta, 14), Some(true));
    // The 2010 bit means nothing to a 2013+ reader, and the reverse.
    assert_eq!(effort_driven(&meta, 16), Some(false));
    meta[11] = 0;
    meta[13] = 0x08;
    assert_eq!(effort_driven(&meta, 15), Some(true));
    assert_eq!(effort_driven(&meta, 14), Some(false));
    assert_eq!(effort_driven(&[0; 8], 14), None);
}
