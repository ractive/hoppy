use crate::auth;
use crate::cli::{AuthAction, OutputFormat};
use crate::output;
use anyhow::{Context, Result};
use bunny_net_api::core::ApiError;
use bunny_net_api::core::types::BillingDetails;

// ---------------------------------------------------------------------------
// Display row
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, tabled::Tabled)]
struct AccountRow {
    #[tabled(rename = "Field")]
    field: String,
    #[tabled(rename = "Value")]
    value: String,
}

/// `true` when bunny recognised the scoped key and only refused the billing
/// data, normally because the key has no `Billing.Read` permission.
///
/// A key used from an IP address it does not allow gets the identical error,
/// so this proves the key exists and has not expired, not that it can be used
/// from here.
fn is_known_scoped_key(err: &anyhow::Error) -> bool {
    err.downcast_ref::<ApiError>()
        .is_some_and(|e| e.error_key == "scopedApiKey.forbidden")
}

fn billing_to_rows(b: &BillingDetails) -> Vec<AccountRow> {
    let auto_pay = if b.automatic_recharge_enabled {
        format!(
            "enabled (threshold ${:.2}, amount ${:.2})",
            b.automatic_recharge_threshold, b.automatic_payment_amount
        )
    } else {
        "disabled".to_owned()
    };

    let payment_method = match (
        &b.automatic_payment_card_type,
        &b.automatic_payment_identifier,
    ) {
        (Some(card_type), Some(identifier)) => format!("{card_type} {identifier}"),
        (Some(card_type), None) => card_type.clone(),
        _ => "-".to_owned(),
    };

    let bandwidth_gb = b.monthly_bandwidth_used / 1_073_741_824;
    let bandwidth_remainder = (b.monthly_bandwidth_used % 1_073_741_824) * 100 / 1_073_741_824;

    vec![
        AccountRow {
            field: "API Key".to_owned(),
            value: "valid".to_owned(),
        },
        AccountRow {
            field: "Balance".to_owned(),
            value: format!("${:.4}", b.balance),
        },
        AccountRow {
            field: "This Month Charges".to_owned(),
            value: format!("${:.4}", b.this_month_charges),
        },
        AccountRow {
            field: "Billing Enabled".to_owned(),
            value: b.billing_enabled.to_string(),
        },
        AccountRow {
            field: "Auto Recharge".to_owned(),
            value: auto_pay,
        },
        AccountRow {
            field: "Payment Method".to_owned(),
            value: payment_method,
        },
        AccountRow {
            field: "Monthly Bandwidth".to_owned(),
            value: format!("{bandwidth_gb}.{bandwidth_remainder:02} GB"),
        },
    ]
}

// ---------------------------------------------------------------------------
// Top-level handler
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub async fn handle(
    action: &AuthAction,
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    _yes: bool,
    quiet: bool,
    reveal: bool,
    record: Option<&str>,
) -> Result<()> {
    match action {
        AuthAction::Check => handle_check(format, debug, dry_run, quiet, reveal, record).await,
    }
}

async fn handle_check(
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    quiet: bool,
    reveal: bool,
    record: Option<&str>,
) -> Result<()> {
    let client = auth::core_client(&auth::ClientOpts {
        debug,
        dry_run,
        record,
        reveal_secrets: reveal,
    })?;
    let billing = match client.get_billing().await {
        Ok(billing) => billing,
        Err(err) if is_known_scoped_key(&err) => {
            if !quiet {
                print_scoped_without_billing(format);
            }
            return Ok(());
        }
        Err(err) => return Err(err),
    };

    // `auth check` is a predicate command: exit code carries the
    // success/failure signal. Under `--quiet` we skip the payload entirely
    // so it can be used as `if hoppy auth check --quiet; then ...`.
    if quiet {
        return Ok(());
    }

    match format {
        OutputFormat::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(&billing).context("failed to serialize to JSON")?
            );
        }
        _ => {
            let rows = billing_to_rows(&billing);
            output::print_data(&rows, format);
        }
    }

    output::hints::tip("hoppy pull-zone list");
    Ok(())
}

fn print_scoped_without_billing(format: OutputFormat) {
    if let OutputFormat::Json = format {
        println!(
            "{:#}",
            serde_json::json!({ "ApiKey": "recognised", "Scoped": true, "BillingAccess": false })
        );
        return;
    }
    let row = |field: &str, value: &str| AccountRow {
        field: field.to_owned(),
        value: value.to_owned(),
    };
    output::print_data(
        &[
            row("API Key", "recognised (scoped)"),
            row(
                "Billing",
                "refused: no Billing.Read permission, or this IP is not allowed",
            ),
        ],
        format,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api_error(error_key: &str, status_code: u16) -> anyhow::Error {
        anyhow::Error::new(ApiError {
            message: String::new(),
            error_key: error_key.to_owned(),
            status_code,
        })
    }

    #[test]
    fn only_a_scoped_forbidden_error_counts_as_recognised() {
        assert!(is_known_scoped_key(&api_error(
            "scopedApiKey.forbidden",
            403
        )));
        assert!(!is_known_scoped_key(&api_error(
            "authentication.failed",
            401
        )));
        assert!(!is_known_scoped_key(&anyhow::anyhow!("connection refused")));
    }
}
