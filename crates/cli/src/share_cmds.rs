//! `share login | logout | status`, and `vehicles share` / `saves share`:
//! sharing through ksamods.gg (M8, RFC 0085 and 0094).

use ksamods_ops::share::{self, NewListing};
use ksamods_ops::text;
use ksamods_ops::user_data::Kind;
use rust_i18n::t;

use crate::setup::{fail, ops_failed};
use crate::{Reported, ShareArgs};

pub fn login() -> Result<(), Reported> {
    let code = share::sign_in_start().map_err(ops_failed)?;
    println!(
        "{}",
        t!("share.open_page", page = code.page(), code = code.user_code)
    );
    share::sign_in_wait(&code, &|| false).map_err(ops_failed)?;
    println!("{}", t!("share.signed_in"));
    Ok(())
}

pub fn logout() -> Result<(), Reported> {
    share::sign_out().map_err(ops_failed)?;
    println!("{}", t!("share.signed_out"));
    Ok(())
}

pub fn status() -> Result<(), Reported> {
    let line = if share::signed_in() {
        t!("share.status_in")
    } else {
        t!("share.status_out")
    };
    println!("{line}");
    Ok(())
}

/// Finds what the vehicle or save needs, shows it, uploads it and, unless
/// the host's checks fail, publishes it.
pub fn share(kind: Kind, args: ShareArgs) -> Result<(), Reported> {
    let prepared =
        share::prepare(args.target.instance.as_deref(), kind, &args.name).map_err(ops_failed)?;
    if let Some(problem) = &prepared.name_problem {
        return Err(fail(t!(
            "share.bad_name",
            name = prepared.entry.name,
            reason = text::name_problem(problem)
        )));
    }
    let needs: Vec<_> = prepared
        .needs
        .iter()
        .filter(|n| !args.without.iter().any(|w| w.eq_ignore_ascii_case(&n.id)))
        .cloned()
        .collect();
    println!("{}", t!("share.needs_heading", name = prepared.entry.name));
    if needs.is_empty() {
        println!("  {}", t!("share.needs_none"));
    }
    for n in &needs {
        match &n.min {
            Some(min) => println!("  {} >= {min}", n.id),
            None => println!("  {}", n.id),
        }
    }
    for (id, mods) in &prepared.ambiguous {
        println!(
            "  ! {}",
            t!("share.ambiguous", id = id, mods = mods.join(", "))
        );
    }
    if !prepared.extra_files.is_empty() {
        println!("{}", t!("share.extra_files"));
        for f in &prepared.extra_files {
            println!("  {f}");
        }
    }
    let new = match &args.listing {
        Some(_) => None,
        None => {
            let (Some(id), Some(summary), Some(license)) = (&args.id, &args.summary, &args.license)
            else {
                return Err(fail(t!("share.need_fields")));
            };
            if args.authors.is_empty() {
                return Err(fail(t!("share.need_fields")));
            }
            Some(NewListing {
                id: id.clone(),
                name: prepared.entry.name.clone(),
                authors: args.authors.clone(),
                summary: summary.clone(),
                license: license.clone(),
                description: args.description.clone(),
                tags: args.tags.clone(),
            })
        }
    };
    if args.dry_run {
        println!("{}", t!("plan.dry_run"));
        return Ok(());
    }

    let upload = share::upload(&prepared, &needs, args.listing.as_deref()).map_err(ops_failed)?;
    for c in &upload.checks {
        let mark = if c.passed { "ok" } else { "!!" };
        println!(
            "  {mark} {}  {}",
            c.name,
            c.message.as_deref().unwrap_or("")
        );
    }
    if upload.checks.iter().any(|c| !c.passed) {
        return Err(fail(t!("share.checks_failed")));
    }
    let Some(version) = args.version.clone().or(upload.version.clone()) else {
        return Err(fail(t!("share.need_version")));
    };
    let published = share::publish(&upload.upload, &version, new.as_ref()).map_err(ops_failed)?;
    println!(
        "{}",
        t!(
            "share.published",
            id = published.id,
            version = published.version,
            page = share::page(kind, &published.id)
        )
    );
    if let Some(pr) = &published.pull_request {
        println!("{}", t!("share.pull_request", url = pr));
    }
    Ok(())
}
