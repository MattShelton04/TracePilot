use crate::Result;
use rusqlite::{Connection, params_from_iter, types::ToSql};
use tracepilot_core::analytics::types::ModelDistEntry;
use tracepilot_core::provider::SessionSource;

/// Raw row type returned by model-distribution queries before the `i64` sentinel
/// for `has_reasoning` is converted to `bool`.
type ModelDistRawRow = (
    String,
    i64,
    i64,
    i64,
    i64,
    i64,
    f64,
    i64,
    i64,
    bool,
    i64,
    bool,
    i64,
    i64,
    i64,
    i64,
    SessionSource,
    Option<f64>,
    bool,
);

pub(in crate::index_db) fn query_model_distribution(
    conn: &Connection,
    sql: &str,
    refs: &[&dyn ToSql],
) -> Result<(Vec<ModelDistEntry>, i64, i64)> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params_from_iter(refs.iter().copied()), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            // This legacy DTO aggregates Copilot premium-request charges,
            // not provider USD costs. No contributing charges is an empty sum.
            row.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
            row.get::<_, i64>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, i64>(9)?,
            row.get::<_, i64>(10)?,
            row.get::<_, i64>(11)?,
            row.get::<_, i64>(12)?,
            row.get::<_, i64>(13)?,
            row.get::<_, i64>(14)?,
            row.get::<_, i64>(15)?,
            row.get::<_, String>(16)?,
            row.get::<_, Option<f64>>(17)?,
            row.get::<_, bool>(18)?,
        ))
    })?;
    let mut entries: Vec<ModelDistRawRow> = Vec::new();
    let mut grand_total: i64 = 0;
    let mut total_cache_read_tokens: i64 = 0;
    let mut total_input_tokens: i64 = 0;
    for row in rows {
        let (
            model,
            tokens,
            input_t,
            output_t,
            cache_read,
            cache_write,
            cost,
            request_count,
            reasoning_sum,
            has_reasoning,
            total_nano_aiu,
            has_observed,
            unobserved_input,
            unobserved_output,
            unobserved_cache_read,
            unobserved_cache_write,
            source,
            cost_usd,
            cost_usd_partial,
        ) = row?;
        total_cache_read_tokens += cache_read;
        total_input_tokens += input_t;
        // A source this build does not know is left out, not misattributed.
        let Some(source) = SessionSource::from_stored(&source) else {
            continue;
        };
        grand_total += tokens;
        entries.push((
            model,
            tokens,
            input_t,
            output_t,
            cache_read,
            cache_write,
            cost,
            request_count,
            reasoning_sum,
            has_reasoning != 0,
            total_nano_aiu,
            has_observed != 0,
            unobserved_input,
            unobserved_output,
            unobserved_cache_read,
            unobserved_cache_write,
            source,
            cost_usd,
            cost_usd_partial,
        ));
    }
    let dist = entries
        .into_iter()
        .map(
            |(
                model,
                tokens,
                input_t,
                output_t,
                cache_read,
                cache_write,
                cost,
                request_count,
                reasoning_sum,
                has_reasoning,
                total_nano_aiu,
                has_observed,
                unobserved_input,
                unobserved_output,
                unobserved_cache_read,
                unobserved_cache_write,
                source,
                cost_usd,
                cost_usd_partial,
            )| {
                let percentage = if grand_total > 0 {
                    (tokens as f64 / grand_total as f64) * 100.0
                } else {
                    0.0
                };
                ModelDistEntry {
                    model,
                    source,
                    tokens: tokens as u64,
                    percentage,
                    input_tokens: input_t as u64,
                    output_tokens: output_t as u64,
                    cache_read_tokens: cache_read as u64,
                    cache_write_tokens: cache_write as u64,
                    premium_requests: cost,
                    request_count: request_count as u64,
                    reasoning_tokens: if has_reasoning {
                        Some(reasoning_sum as u64)
                    } else {
                        None
                    },
                    total_nano_aiu: has_observed.then_some(total_nano_aiu.max(0) as u64),
                    unobserved_input_tokens: unobserved_input.max(0) as u64,
                    unobserved_output_tokens: unobserved_output.max(0) as u64,
                    unobserved_cache_read_tokens: unobserved_cache_read.max(0) as u64,
                    unobserved_cache_write_tokens: unobserved_cache_write.max(0) as u64,
                    cost_usd,
                    cost_usd_partial,
                }
            },
        )
        .collect();
    Ok((dist, total_cache_read_tokens, total_input_tokens))
}
