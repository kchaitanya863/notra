//! Database Query Engine: computes Rollups, Formulas, Filters, Multi-Column Sorts,
//! and Table Footer Aggregations identically across Web, Desktop, Mobile, and CLI.

use crate::formula::evaluate_formula;
use crate::model::{
    AggregationType, ComputedRow, Database, DatabaseRow, DatabaseView, FilterCombinator,
    FilterCondition, FilterGroup, FilterOp, PropertySchema, PropertyType, PropertyValue,
    QueryResult, RollupFunction, SortDirection, SortRule,
};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

/// Execute a full query against a database using the specified view (or optional ad-hoc overrides).
/// `related_rows_by_db` provides rows of target databases for `Rollup` evaluation.
pub fn execute_database_query(
    database: &Database,
    rows: Vec<DatabaseRow>,
    view: Option<&DatabaseView>,
    filter_override: Option<&FilterGroup>,
    sorts_override: Option<&[SortRule]>,
    related_rows_by_db: &HashMap<String, Vec<DatabaseRow>>,
) -> QueryResult {
    // 1. Compute dynamic properties (CreatedTime, UpdatedTime, Rollup, Formula)
    let mut computed_rows: Vec<ComputedRow> = rows
        .into_iter()
        .filter(|r| r.deleted_at.is_none())
        .map(|row| {
            let computed = compute_row_properties(database, &row, related_rows_by_db);
            ComputedRow { row, computed }
        })
        .collect();

    // 2. Filter
    let active_filter = filter_override.or_else(|| view.map(|v| &v.filter));
    if let Some(filter) = active_filter {
        if !filter.conditions.is_empty() {
            computed_rows.retain(|cr| matches_filter_group(cr, filter));
        }
    }

    // 3. Sort
    let active_sorts: &[SortRule] = sorts_override
        .or_else(|| view.map(|v| v.sorts.as_slice()))
        .unwrap_or(&[]);
    if !active_sorts.is_empty() {
        computed_rows.sort_by(|a, b| compare_rows(a, b, active_sorts));
    } else {
        computed_rows.sort_by(|a, b| a.row.position.cmp(&b.row.position));
    }

    // 4. Aggregations
    let mut aggregations = BTreeMap::new();
    if let Some(v) = view {
        for (prop_id, agg_type) in &v.aggregations {
            if *agg_type != AggregationType::None {
                let val = compute_aggregation(&computed_rows, prop_id, *agg_type);
                aggregations.insert(prop_id.clone(), val);
            }
        }
    }

    let total_count = computed_rows.len();
    QueryResult {
        database: database.clone(),
        view: view.cloned(),
        rows: computed_rows,
        total_count,
        aggregations,
    }
}

fn compute_row_properties(
    database: &Database,
    row: &DatabaseRow,
    related_rows_by_db: &HashMap<String, Vec<DatabaseRow>>,
) -> BTreeMap<String, PropertyValue> {
    let mut all_values = row.properties.clone();
    let mut computed = BTreeMap::new();

    // First pass: CreatedTime, UpdatedTime, Rollup
    for prop in &database.properties {
        match &prop.property_type {
            PropertyType::CreatedTime => {
                let v = PropertyValue::Text(row.created_at.format("%Y-%m-%d %H:%M").to_string());
                all_values.insert(prop.id.clone(), v.clone());
                computed.insert(prop.id.clone(), v);
            }
            PropertyType::UpdatedTime => {
                let v = PropertyValue::Text(row.updated_at.format("%Y-%m-%d %H:%M").to_string());
                all_values.insert(prop.id.clone(), v.clone());
                computed.insert(prop.id.clone(), v);
            }
            PropertyType::Rollup {
                relation_property_id,
                target_property_id,
                function,
            } => {
                let v = compute_rollup(
                    database,
                    row,
                    relation_property_id,
                    target_property_id,
                    *function,
                    related_rows_by_db,
                );
                all_values.insert(prop.id.clone(), v.clone());
                computed.insert(prop.id.clone(), v);
            }
            _ => {}
        }
    }

    // Second pass: Formulas (may reference base properties and rollups)
    for prop in &database.properties {
        if let PropertyType::Formula { expression } = &prop.property_type {
            let v = evaluate_formula(expression, &database.properties, &all_values)
                .unwrap_or_else(|e| PropertyValue::Text(format!("#ERR: {e}")));
            all_values.insert(prop.id.clone(), v.clone());
            computed.insert(prop.id.clone(), v);
        }
    }

    computed
}

fn compute_rollup(
    database: &Database,
    row: &DatabaseRow,
    relation_property_id: &str,
    target_property_id: &str,
    function: RollupFunction,
    related_rows_by_db: &HashMap<String, Vec<DatabaseRow>>,
) -> PropertyValue {
    let target_db_id = database.properties.iter().find_map(|p| {
        if p.id == relation_property_id {
            if let PropertyType::Relation { target_database_id } = &p.property_type {
                return Some(target_database_id.as_str());
            }
        }
        None
    });
    let Some(target_db_id) = target_db_id else {
        return PropertyValue::Empty;
    };
    let linked_ids = match row.properties.get(relation_property_id) {
        Some(PropertyValue::Relation(ids)) => ids,
        _ => return PropertyValue::Number(0.0),
    };
    let Some(target_rows) = related_rows_by_db.get(target_db_id) else {
        return PropertyValue::Number(0.0);
    };

    let matched: Vec<&DatabaseRow> = target_rows
        .iter()
        .filter(|r| r.deleted_at.is_none() && linked_ids.contains(&r.id))
        .collect();

    match function {
        RollupFunction::CountAll => PropertyValue::Number(matched.len() as f64),
        RollupFunction::CountValues => {
            let cnt = matched
                .iter()
                .filter(|r| {
                    r.properties
                        .get(target_property_id)
                        .map(|v| !v.is_empty())
                        .unwrap_or(false)
                })
                .count();
            PropertyValue::Number(cnt as f64)
        }
        RollupFunction::Sum => {
            let sum: f64 = matched
                .iter()
                .filter_map(|r| match r.properties.get(target_property_id) {
                    Some(PropertyValue::Number(n)) => Some(*n),
                    _ => None,
                })
                .sum();
            PropertyValue::Number(sum)
        }
        RollupFunction::Average => {
            let nums: Vec<f64> = matched
                .iter()
                .filter_map(|r| match r.properties.get(target_property_id) {
                    Some(PropertyValue::Number(n)) => Some(*n),
                    _ => None,
                })
                .collect();
            if nums.is_empty() {
                PropertyValue::Number(0.0)
            } else {
                PropertyValue::Number(nums.iter().sum::<f64>() / nums.len() as f64)
            }
        }
        RollupFunction::Min => {
            let min = matched
                .iter()
                .filter_map(|r| match r.properties.get(target_property_id) {
                    Some(PropertyValue::Number(n)) => Some(*n),
                    _ => None,
                })
                .fold(f64::INFINITY, f64::min);
            if min.is_infinite() {
                PropertyValue::Empty
            } else {
                PropertyValue::Number(min)
            }
        }
        RollupFunction::Max => {
            let max = matched
                .iter()
                .filter_map(|r| match r.properties.get(target_property_id) {
                    Some(PropertyValue::Number(n)) => Some(*n),
                    _ => None,
                })
                .fold(f64::NEG_INFINITY, f64::max);
            if max.is_infinite() {
                PropertyValue::Empty
            } else {
                PropertyValue::Number(max)
            }
        }
        RollupFunction::PercentChecked => {
            if matched.is_empty() {
                return PropertyValue::Number(0.0);
            }
            let checked = matched
                .iter()
                .filter(|r| {
                    matches!(
                        r.properties.get(target_property_id),
                        Some(PropertyValue::Checkbox(true))
                    )
                })
                .count();
            PropertyValue::Number((checked as f64 / matched.len() as f64) * 100.0)
        }
    }
}

fn get_row_value<'a>(cr: &'a ComputedRow, prop_id: &str) -> &'a PropertyValue {
    cr.computed
        .get(prop_id)
        .or_else(|| cr.row.properties.get(prop_id))
        .unwrap_or(&PropertyValue::Empty)
}

fn matches_filter_group(cr: &ComputedRow, group: &FilterGroup) -> bool {
    if group.conditions.is_empty() {
        return true;
    }
    match group.combinator {
        FilterCombinator::And => group.conditions.iter().all(|c| matches_condition(cr, c)),
        FilterCombinator::Or => group.conditions.iter().any(|c| matches_condition(cr, c)),
    }
}

fn matches_condition(cr: &ComputedRow, cond: &FilterCondition) -> bool {
    let val = get_row_value(cr, &cond.property_id);
    let target_str = cond
        .value
        .as_ref()
        .map(|v| match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            other => other.to_string(),
        })
        .unwrap_or_default();
    let target_num = cond
        .value
        .as_ref()
        .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));

    match cond.op {
        FilterOp::IsEmpty => val.is_empty(),
        FilterOp::IsNotEmpty => !val.is_empty(),
        FilterOp::Equals => val.as_text().eq_ignore_ascii_case(&target_str),
        FilterOp::NotEquals => !val.as_text().eq_ignore_ascii_case(&target_str),
        FilterOp::Contains => val
            .as_text()
            .to_lowercase()
            .contains(&target_str.to_lowercase()),
        FilterOp::NotContains => !val
            .as_text()
            .to_lowercase()
            .contains(&target_str.to_lowercase()),
        FilterOp::GreaterThan => match (val, target_num) {
            (PropertyValue::Number(n), Some(t)) => *n > t,
            _ => val.as_text() > target_str,
        },
        FilterOp::GreaterOrEqual => match (val, target_num) {
            (PropertyValue::Number(n), Some(t)) => *n >= t,
            _ => val.as_text() >= target_str,
        },
        FilterOp::LessThan => match (val, target_num) {
            (PropertyValue::Number(n), Some(t)) => *n < t,
            _ => val.as_text() < target_str,
        },
        FilterOp::LessOrEqual => match (val, target_num) {
            (PropertyValue::Number(n), Some(t)) => *n <= t,
            _ => val.as_text() <= target_str,
        },
        FilterOp::Before => match val {
            PropertyValue::Date { start, .. } => start.as_str() < target_str.as_str(),
            _ => val.as_text() < target_str,
        },
        FilterOp::After => match val {
            PropertyValue::Date { start, .. } => start.as_str() > target_str.as_str(),
            _ => val.as_text() > target_str,
        },
    }
}

fn compare_rows(a: &ComputedRow, b: &ComputedRow, sorts: &[SortRule]) -> Ordering {
    for rule in sorts {
        let va = get_row_value(a, &rule.property_id);
        let vb = get_row_value(b, &rule.property_id);
        let ord = match (va, vb) {
            (PropertyValue::Number(x), PropertyValue::Number(y)) => {
                x.partial_cmp(y).unwrap_or(Ordering::Equal)
            }
            (PropertyValue::Checkbox(x), PropertyValue::Checkbox(y)) => x.cmp(y),
            _ => va
                .as_text()
                .to_lowercase()
                .cmp(&vb.as_text().to_lowercase()),
        };
        let ord = match rule.direction {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.row.position.cmp(&b.row.position)
}

fn compute_aggregation(
    rows: &[ComputedRow],
    prop_id: &str,
    agg: AggregationType,
) -> serde_json::Value {
    let total = rows.len();
    match agg {
        AggregationType::None => serde_json::Value::Null,
        AggregationType::CountAll => serde_json::json!(total),
        AggregationType::CountValues | AggregationType::CountNotEmpty => {
            let n = rows
                .iter()
                .filter(|r| !get_row_value(r, prop_id).is_empty())
                .count();
            serde_json::json!(n)
        }
        AggregationType::CountEmpty => {
            let n = rows
                .iter()
                .filter(|r| get_row_value(r, prop_id).is_empty())
                .count();
            serde_json::json!(n)
        }
        AggregationType::PercentEmpty => {
            if total == 0 {
                return serde_json::json!("0%");
            }
            let n = rows
                .iter()
                .filter(|r| get_row_value(r, prop_id).is_empty())
                .count();
            serde_json::json!(format!("{}%", (n * 100) / total))
        }
        AggregationType::PercentNotEmpty => {
            if total == 0 {
                return serde_json::json!("0%");
            }
            let n = rows
                .iter()
                .filter(|r| !get_row_value(r, prop_id).is_empty())
                .count();
            serde_json::json!(format!("{}%", (n * 100) / total))
        }
        AggregationType::Sum => {
            let sum: f64 = rows
                .iter()
                .filter_map(|r| match get_row_value(r, prop_id) {
                    PropertyValue::Number(n) => Some(*n),
                    _ => None,
                })
                .sum();
            serde_json::json!((sum * 100.0).round() / 100.0)
        }
        AggregationType::Average => {
            let nums: Vec<f64> = rows
                .iter()
                .filter_map(|r| match get_row_value(r, prop_id) {
                    PropertyValue::Number(n) => Some(*n),
                    _ => None,
                })
                .collect();
            if nums.is_empty() {
                serde_json::json!(0)
            } else {
                let avg = nums.iter().sum::<f64>() / nums.len() as f64;
                serde_json::json!((avg * 100.0).round() / 100.0)
            }
        }
        AggregationType::Min => {
            let min = rows
                .iter()
                .filter_map(|r| match get_row_value(r, prop_id) {
                    PropertyValue::Number(n) => Some(*n),
                    _ => None,
                })
                .fold(f64::INFINITY, f64::min);
            if min.is_infinite() {
                serde_json::Value::Null
            } else {
                serde_json::json!(min)
            }
        }
        AggregationType::Max => {
            let max = rows
                .iter()
                .filter_map(|r| match get_row_value(r, prop_id) {
                    PropertyValue::Number(n) => Some(*n),
                    _ => None,
                })
                .fold(f64::NEG_INFINITY, f64::max);
            if max.is_infinite() {
                serde_json::Value::Null
            } else {
                serde_json::json!(max)
            }
        }
    }
}

/// Helper to get the title property ID of a database schema.
pub fn title_property_id(properties: &[PropertySchema]) -> Option<&str> {
    properties
        .iter()
        .find(|p| matches!(p.property_type, PropertyType::Title))
        .map(|p| p.id.as_str())
}
