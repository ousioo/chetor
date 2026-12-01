use crate::serving::EligibleServingWorker;
use std::{
    fs, io,
    net::{IpAddr, SocketAddr},
    path::Path,
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InboundValidationPolicy {
    pub allow_wildcard_listeners: bool,
    pub allow_unauthenticated_loopback_tests: bool,
}

impl InboundValidationPolicy {
    pub fn from_deployment_environment() -> Self {
        Self::from_deployment_values(
            &std::env::var("CHETOR_ENV").unwrap_or_default(),
            &std::env::var("CHETOR_XRAY_ALLOW_WILDCARD_BIND").unwrap_or_default(),
            &std::env::var("CHETOR_XRAY_DEV_ALLOW_UNAUTHENTICATED_LOOPBACK").unwrap_or_default(),
        )
    }

    fn from_deployment_values(environment: &str, wildcard: &str, dev_loopback: &str) -> Self {
        let allow_wildcard_listeners = wildcard.eq_ignore_ascii_case("true");
        let allow_unauthenticated_loopback_tests = environment.eq_ignore_ascii_case("development")
            && dev_loopback.eq_ignore_ascii_case("true");
        Self {
            allow_wildcard_listeners,
            allow_unauthenticated_loopback_tests,
        }
    }
}
pub fn set_strategy(path: &Path, strategy: &str) -> io::Result<()> {
    if strategy != "leastPing" && strategy != "leastLoad" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported Xray strategy",
        ));
    }
    let mut text = fs::read_to_string(path)?;
    let routing = property_object(&text, "routing", "routing")?;
    let routing_end = matching(&text, routing, '{', '}')?;
    let mut routing_object = text[routing..=routing_end].to_string();
    let balancers = property_array(&routing_object, "balancers", "routing.balancers")?;
    let balancers_end = matching(&routing_object, balancers, '[', ']')?;
    let mut objects = array_objects(&routing_object[balancers + 1..balancers_end])?;
    let Some(pool) = objects
        .iter_mut()
        .find(|object| string_property(object, "tag") == Some("tor-pool"))
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Xray balancer 'tor-pool' missing",
        ));
    };
    let strategy_start = property_object(pool, "strategy", "routing.balancers[].strategy")?;
    let strategy_end = matching(pool, strategy_start, '{', '}')?;
    let mut strategy_object = pool[strategy_start..=strategy_end].to_string();
    set_string_property(&mut strategy_object, "type", strategy)?;
    pool.replace_range(strategy_start..=strategy_end, &strategy_object);
    routing_object.replace_range(
        balancers..=balancers_end,
        &format!("[{}]", objects.join(",")),
    );
    text.replace_range(routing..=routing_end, &routing_object);
    write_private_config(path, &text)
}

pub fn configure_default_workers(path: &Path, workers: &[(String, u16)]) -> io::Result<()> {
    let mut text = fs::read_to_string(path)?;
    let out_start = property_array(&text, "outbounds", "outbounds")?;
    let out_end = matching(&text, out_start, '[', ']')?;
    let mut objects = array_objects(&text[out_start + 1..out_end])?;
    objects.retain(|obj| !(obj.contains("\"tag\":\"tor-") || obj.contains("\"tag\": \"tor-")));
    for (id, port) in workers {
        if !matches!(*port, 20000..=20004) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid default worker SOCKS port",
            ));
        }
        objects.push(format!("{{\"tag\":\"tor-default-{id}\",\"protocol\":\"socks\",\"settings\":{{\"servers\":[{{\"address\":\"127.0.0.1\",\"port\":{port}}}]}}}}"));
    }
    text.replace_range(out_start..=out_end, &format!("[{}]", objects.join(",")));
    let balancers = text.find("\"balancers\"");
    if balancers.is_some() {
        let balancers = property_array(&text, "balancers", "routing.balancers")?;
        let end = matching(&text, balancers, '[', ']')?;
        let section = &text[balancers..=end];
        let tag_pos = section.find("\"tag\"").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray field 'routing.balancers[].tag' missing",
            )
        })?;
        let selector_pos = section[tag_pos..]
            .find("\"selector\"")
            .map(|n| tag_pos + n)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Xray field 'routing.balancers[].selector' missing",
                )
            })?;
        let open_rel = section[selector_pos..].find('[').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray field 'routing.balancers[].selector' must be an array",
            )
        })?;
        let selector_open = balancers + selector_pos + open_rel;
        let selector_close = matching(&text, selector_open, '[', ']')?;
        let selectors = workers
            .iter()
            .map(|(id, _)| format!("\"tor-default-{id}\""))
            .collect::<Vec<_>>()
            .join(",");
        text.replace_range(selector_open..=selector_close, &format!("[{selectors}]"));
    }
    let rules = property_array(&text, "rules", "routing.rules")?;
    let rules_end = matching(&text, rules, '[', ']')?;
    let section = &text[rules + 1..rules_end];
    let mut rules_objects = array_objects(section)?;
    for rule in &mut rules_objects {
        let default_worker_route = rule.contains("\"inboundTag\"")
            && (rule.contains("test") || rule.contains("lan-tor") || rule.contains("vless-tor"));
        if !default_worker_route {
            continue;
        }
        if workers.is_empty() {
            set_route_target(rule, false, "blocked");
        } else if balancers.is_some() {
            set_route_target(rule, true, "tor-pool");
        } else {
            set_route_target(rule, false, &format!("tor-default-{}", workers[0].0));
        }
    }
    text.replace_range(rules..=rules_end, &format!("[{}]", rules_objects.join(",")));
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

/// Build a custom-worker runtime configuration from an immutable source template.
/// `workers` contains serving worker IDs only; tester and inactive ports are rejected.
pub fn configure_custom_workers(
    template: &Path,
    output: &Path,
    serving_worker_count: usize,
    workers: &[(usize, u16)],
) -> io::Result<()> {
    if !(1..=10).contains(&serving_worker_count) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "serving worker count must be 1..=10",
        ));
    }
    let mut ids = std::collections::BTreeSet::new();
    for (id, port) in workers {
        if !(1..=serving_worker_count).contains(id)
            || *port != 19059 + *id as u16
            || !ids.insert(*id)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid, duplicate, or non-serving custom worker",
            ));
        }
    }

    let mut text = fs::read_to_string(template)?;
    let outbounds = property_array(&text, "outbounds", "outbounds")?;
    let outbounds_end = matching(&text, outbounds, '[', ']')?;
    let mut outbound_objects = array_objects(&text[outbounds + 1..outbounds_end])?;
    outbound_objects.retain(|object| {
        string_property(object, "tag")
            .and_then(custom_worker_tag_id)
            .is_none()
    });
    for (id, port) in workers {
        outbound_objects.push(format!("{{\"tag\":\"tor-{id}\",\"protocol\":\"socks\",\"settings\":{{\"servers\":[{{\"address\":\"127.0.0.1\",\"port\":{port}}}]}}}}"));
    }
    text.replace_range(
        outbounds..=outbounds_end,
        &format!("[{}]", outbound_objects.join(",")),
    );

    let routing = property_object(&text, "routing", "routing")?;
    let routing_end = matching(&text, routing, '{', '}')?;
    let mut routing_object = text[routing..=routing_end].to_string();
    let mut balancers = match property_array(&routing_object, "balancers", "routing.balancers") {
        Ok(start) => {
            let end = matching(&routing_object, start, '[', ']')?;
            array_objects(&routing_object[start + 1..end])?
        }
        Err(_) if routing_object.contains("\"balancers\"") => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray field 'routing.balancers' malformed",
            ));
        }
        Err(_) => Vec::new(),
    };
    let custom_balancer_tags = balancers
        .iter()
        .filter(|object| contains_custom_worker_tag(object))
        .filter_map(|object| string_property(object, "tag").map(str::to_string))
        .collect::<std::collections::HashSet<_>>();
    let template_pool = balancers
        .iter()
        .position(|object| string_property(object, "tag") == Some("tor-pool"))
        .or_else(|| {
            balancers
                .iter()
                .position(|object| contains_custom_worker_tag(object))
        });
    let mut custom_pool = template_pool.map(|index| balancers.remove(index));
    balancers.retain(|object| !contains_custom_worker_tag(object));

    let rules_start = property_array(&routing_object, "rules", "routing.rules")?;
    let rules_end = matching(&routing_object, rules_start, '[', ']')?;
    let mut rules = array_objects(&routing_object[rules_start + 1..rules_end])?;
    let mut routed_custom_traffic = false;
    for rule in &mut rules {
        let balancer = string_property(rule, "balancerTag");
        let outbound = string_property(rule, "outboundTag");
        let targets_custom = balancer
            .is_some_and(|tag| tag == "tor-pool" || custom_balancer_tags.contains(tag))
            || outbound.and_then(custom_worker_tag_id).is_some();
        if !targets_custom {
            continue;
        }
        routed_custom_traffic = true;
        if workers.is_empty() {
            set_route_target(rule, false, "blocked");
        } else {
            set_route_target(rule, true, "tor-pool");
        }
    }
    if !routed_custom_traffic {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Xray config has no custom-worker routing rule",
        ));
    }
    routing_object.replace_range(rules_start..=rules_end, &format!("[{}]", rules.join(",")));

    if workers.is_empty() {
        if !outbound_objects.iter().any(|object| {
            string_property(object, "tag") == Some("blocked")
                && string_property(object, "protocol") == Some("blackhole")
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray config requires a blackhole 'blocked' outbound for empty custom pool",
            ));
        }
    } else {
        let selector = workers
            .iter()
            .map(|(id, _)| format!("\"tor-{id}\""))
            .collect::<Vec<_>>()
            .join(",");
        let pool = if let Some(mut object) = custom_pool.take() {
            set_string_property(&mut object, "tag", "tor-pool")?;
            replace_array_property(&mut object, "selector", &format!("[{selector}]"))?;
            object
        } else {
            format!("{{\"tag\":\"tor-pool\",\"selector\":[{selector}],\"strategy\":{{\"type\":\"leastPing\"}}}}")
        };
        balancers.push(pool);
    }
    let balancers_json = format!("[{}]", balancers.join(","));
    replace_or_add_array_property(&mut routing_object, "balancers", &balancers_json)?;
    text.replace_range(routing..=routing_end, &routing_object);

    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = output.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    validate_custom_worker_config(&tmp, workers)?;
    fs::rename(tmp, output)?;
    Ok(())
}

/// Generate one immutable-template-based Xray config for both worker pools.
#[cfg(test)]
pub fn configure_shared_workers(
    template: &Path,
    output: &Path,
    workers: &[EligibleServingWorker],
) -> io::Result<()> {
    configure_shared_workers_with_policy(
        template,
        output,
        workers,
        InboundValidationPolicy::default(),
    )
}

pub fn configure_shared_workers_with_policy(
    template: &Path,
    output: &Path,
    workers: &[EligibleServingWorker],
    policy: InboundValidationPolicy,
) -> io::Result<()> {
    let mut workers = workers.to_vec();
    workers.sort();
    let mut tags = std::collections::HashSet::new();
    for worker in &workers {
        let tor_port_valid = match worker.subsystem {
            crate::serving::WorkerSubsystem::Default => match worker.id.as_str() {
                "direct" => worker.socks_port == 20000,
                "obfs4" => worker.socks_port == 20001,
                "snowflake" => worker.socks_port == 20002,
                "meek" => worker.socks_port == 20004,
                _ => false,
            },
            crate::serving::WorkerSubsystem::Custom => {
                (19060..=19069).contains(&worker.socks_port)
                    && worker
                        .id
                        .parse::<usize>()
                        .is_ok_and(|id| (1..=10).contains(&id))
                    && worker.socks_port == 19059 + worker.id.parse::<u16>().unwrap_or(0)
            }
        };
        if !tor_port_valid || worker.adapter_port().is_none() || !tags.insert(worker.outbound_tag())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid or duplicate shared serving worker",
            ));
        }
    }

    let mut text = fs::read_to_string(template)?;
    if direct_property_value(&text, "dns")?.is_some() {
        return Err(invalid_xray(
            "shared Xray template must not define DNS; use pinned worker adapters",
        ));
    }
    let proxy_tags = validate_shared_proxy_inbounds(&text, policy)?;
    let (outbounds, outbounds_end) = direct_array_property_range(&text, "outbounds")?;
    let mut outbound_objects = array_objects(&text[outbounds + 1..outbounds_end])?;
    outbound_objects
        .retain(|object| string_property(object, "tag").is_none_or(|tag| !tag.starts_with("tor-")));
    if let Some(blocked) = outbound_objects
        .iter()
        .find(|object| string_property(object, "tag") == Some("blocked"))
    {
        if string_property(blocked, "protocol") != Some("blackhole") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "shared Xray config requires 'blocked' blackhole outbound",
            ));
        }
    } else {
        outbound_objects.push(r#"{"tag":"blocked","protocol":"blackhole"}"#.into());
    }
    let blocked_index = outbound_objects
        .iter()
        .position(|object| string_property(object, "tag") == Some("blocked"))
        .ok_or_else(|| invalid_xray("shared Xray config requires 'blocked' outbound"))?;
    let blocked_outbound = outbound_objects.remove(blocked_index);
    outbound_objects.insert(0, blocked_outbound);
    let blackhole_tags = outbound_objects
        .iter()
        .filter_map(|object| {
            (string_property(object, "protocol") == Some("blackhole"))
                .then(|| string_property(object, "tag").map(str::to_string))
                .flatten()
        })
        .collect::<std::collections::HashSet<_>>();
    for worker in &workers {
        outbound_objects.push(format!(
            "{{\"tag\":\"{}\",\"protocol\":\"socks\",\"targetStrategy\":\"AsIs\",\"settings\":{{\"servers\":[{{\"address\":\"127.0.0.1\",\"port\":{}}}]}}}}",
            worker.outbound_tag(),
            worker.adapter_port().expect("validated adapter allocation")
        ));
    }
    text.replace_range(
        outbounds..=outbounds_end,
        &format!("[{}]", outbound_objects.join(",")),
    );

    let (routing, routing_end) = direct_object_property_range(&text, "routing")?;
    let mut routing_object = text[routing..=routing_end].to_string();
    replace_or_add_string_property(&mut routing_object, "domainStrategy", "AsIs")?;
    let mut balancers = match property_array(&routing_object, "balancers", "routing.balancers") {
        Ok(start) => {
            let end = matching(&routing_object, start, '[', ']')?;
            array_objects(&routing_object[start + 1..end])?
        }
        Err(_) if routing_object.contains("\"balancers\"") => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Xray field 'routing.balancers' malformed",
            ));
        }
        Err(_) => Vec::new(),
    };
    let blackhole_balancers = collect_blackhole_balancer_tags(&balancers, &blackhole_tags)?;
    let worker_balancers = balancers
        .iter()
        .filter_map(|object| {
            let tag = string_property(object, "tag")?;
            let worker_selector = object.contains("tor-");
            ((tag == "tor-pool") || worker_selector).then(|| tag.to_string())
        })
        .collect::<std::collections::HashSet<_>>();
    balancers.retain(|object| {
        !string_property(object, "tag").is_some_and(|tag| worker_balancers.contains(tag))
    });

    if proxy_tags.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "shared Xray config has no tagged proxy inbounds",
        ));
    }

    let rules_start = property_array(&routing_object, "rules", "routing.rules")?;
    let rules_end = matching(&routing_object, rules_start, '[', ']')?;
    let rules = array_objects(&routing_object[rules_start + 1..rules_end])?;
    let mut proxy_rules = Vec::new();
    let mut deny_rules = Vec::new();
    let mut remaining_rules = Vec::new();
    let mut routed_unconditionally = std::collections::BTreeSet::new();
    let (use_balancer, target) = match workers.len() {
        0 => (false, "blocked".to_string()),
        1 => (false, workers[0].outbound_tag()),
        _ => (true, "tor-shared-pool".to_string()),
    };
    for mut rule in rules {
        let tags = string_array_property(&rule, "inboundTag")?;
        let matched = tags
            .iter()
            .filter(|tag| proxy_tags.contains(*tag))
            .cloned()
            .collect::<Vec<_>>();
        if !matched.is_empty() && tags.iter().any(|tag| tag == "chetor-api") {
            return Err(invalid_xray(
                "management API and client-facing inbounds cannot share a routing rule",
            ));
        }
        let target_is_blackhole = string_property(&rule, "outboundTag")
            .is_some_and(|tag| blackhole_tags.contains(tag))
            || string_property(&rule, "balancerTag")
                .is_some_and(|tag| blackhole_balancers.contains(tag));
        if target_is_blackhole {
            deny_rules.push(rule);
            continue;
        }
        let targets_worker = string_property(&rule, "balancerTag")
            .is_some_and(|tag| worker_balancers.contains(tag) || tag == "tor-shared-pool")
            || string_property(&rule, "outboundTag").is_some_and(|tag| tag.starts_with("tor-"));
        if matched.is_empty() && !targets_worker {
            remaining_rules.push(rule);
            continue;
        }
        set_route_target(&mut rule, use_balancer, &target);
        if tags.iter().any(|tag| proxy_tags.contains(tag)) {
            if is_unconditional_inbound_route(&rule) {
                routed_unconditionally.extend(matched.iter().cloned());
            }
            proxy_rules.push(rule);
        } else {
            remaining_rules.push(rule);
        }
    }
    let mut additions = proxy_tags
        .iter()
        .filter(|tag| !routed_unconditionally.contains(*tag))
        .map(|tag| {
            format!(
                "{{\"type\":\"field\",\"inboundTag\":[\"{}\"],\"{}\":\"{}\"}}",
                json_escape(tag),
                if use_balancer {
                    "balancerTag"
                } else {
                    "outboundTag"
                },
                target
            )
        })
        .collect::<Vec<_>>();
    let private_ranges = private_destination_ranges();
    let private_tags = proxy_tags
        .iter()
        .map(|tag| format!("\"{}\"", json_escape(tag)))
        .collect::<Vec<_>>()
        .join(",");
    let private_rule = format!(
        "{{\"type\":\"field\",\"inboundTag\":[{private_tags}],\"ip\":[{}],\"outboundTag\":\"blocked\"}}",
        private_ranges
            .iter()
            .map(|range| format!("\"{range}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    deny_rules.insert(0, private_rule);
    deny_rules.append(&mut proxy_rules);
    deny_rules.append(&mut additions);
    deny_rules.append(&mut remaining_rules);
    routing_object.replace_range(
        rules_start..=rules_end,
        &format!("[{}]", deny_rules.join(",")),
    );

    if workers.len() > 1 {
        let selectors = workers
            .iter()
            .map(|worker| format!("\"{}\"", worker.outbound_tag()))
            .collect::<Vec<_>>()
            .join(",");
        balancers.push(format!(
            "{{\"tag\":\"tor-shared-pool\",\"selector\":[{selectors}],\"fallbackTag\":\"blocked\",\"strategy\":{{\"type\":\"leastPing\"}}}}"
        ));
    }
    replace_or_add_array_property(
        &mut routing_object,
        "balancers",
        &format!("[{}]", balancers.join(",")),
    )?;
    text.replace_range(routing..=routing_end, &routing_object);

    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = output.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    validate_shared_worker_config_with_policy(&tmp, &workers, policy)?;
    fs::rename(tmp, output)?;
    Ok(())
}

#[cfg(test)]
pub fn validate_shared_worker_config(
    path: &Path,
    workers: &[EligibleServingWorker],
) -> io::Result<()> {
    validate_shared_worker_config_with_policy(path, workers, InboundValidationPolicy::default())
}

pub fn validate_shared_worker_config_with_policy(
    path: &Path,
    workers: &[EligibleServingWorker],
    policy: InboundValidationPolicy,
) -> io::Result<()> {
    let text = fs::read_to_string(path)?;
    if direct_property_value(&text, "dns")?.is_some() {
        return Err(invalid_xray(
            "shared Xray config must not define DNS; use pinned worker adapters",
        ));
    }
    let proxy_tags = validate_shared_proxy_inbounds(&text, policy)?;
    let (outbounds, end) = direct_array_property_range(&text, "outbounds")?;
    let objects = array_objects(&text[outbounds + 1..end])?;
    if !objects.first().is_some_and(|object| {
        string_property(object, "tag") == Some("blocked")
            && string_property(object, "protocol") == Some("blackhole")
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "shared Xray config must default to the fail-closed blackhole outbound",
        ));
    }
    for worker in workers {
        let tag = worker.outbound_tag();
        let outbound = objects
            .iter()
            .find(|object| string_property(object, "tag") == Some(tag.as_str()))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "shared worker outbound missing")
            })?;
        let Some(adapter_port) = worker.adapter_port() else {
            return Err(invalid_xray("shared worker adapter port is invalid"));
        };
        if !has_port_value(outbound, adapter_port) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "shared worker adapter outbound port mismatch",
            ));
        }
        if direct_string_property(outbound, "targetStrategy")? != Some("AsIs") {
            return Err(invalid_xray(
                "shared worker SOCKS outbounds must preserve remote hostname resolution",
            ));
        }
    }
    let (routing, routing_end) = direct_object_property_range(&text, "routing")?;
    let routing = &text[routing..=routing_end];
    if direct_string_property(routing, "domainStrategy")? != Some("AsIs") {
        return Err(invalid_xray(
            "shared Xray routing must leave hostname resolution to pinned worker adapters",
        ));
    }
    let rules = property_array(routing, "rules", "routing.rules")?;
    let rules_end = matching(routing, rules, '[', ']')?;
    let rules = array_objects(&routing[rules + 1..rules_end])?;
    let tags = workers
        .iter()
        .map(EligibleServingWorker::outbound_tag)
        .collect::<Vec<_>>();
    let expected_target = match tags.len() {
        0 => "blocked".to_string(),
        1 => tags[0].clone(),
        _ => "tor-shared-pool".to_string(),
    };
    let blackhole_tags = objects
        .iter()
        .filter_map(|object| {
            (string_property(object, "protocol") == Some("blackhole"))
                .then(|| string_property(object, "tag").map(str::to_string))
                .flatten()
        })
        .collect::<std::collections::HashSet<_>>();
    let balancers = match property_array(routing, "balancers", "routing.balancers") {
        Ok(start) => {
            let end = matching(routing, start, '[', ']')?;
            array_objects(&routing[start + 1..end])?
        }
        Err(_) if routing.contains("\"balancers\"") => {
            return Err(invalid_xray("Xray routing balancers are malformed"));
        }
        Err(_) => Vec::new(),
    };
    let blackhole_balancers = collect_blackhole_balancer_tags(&balancers, &blackhole_tags)?;
    let mut catch_all_positions = Vec::new();
    for inbound in &proxy_tags {
        let matching_rules = rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| {
                string_array_property(rule, "inboundTag")
                    .is_ok_and(|tags| tags.iter().any(|tag| tag == inbound))
            })
            .collect::<Vec<_>>();
        let mut has_worker_catch_all = false;
        for (position, rule) in matching_rules {
            let outbound = string_property(rule, "outboundTag");
            let balancer = string_property(rule, "balancerTag");
            let routed_to_expected = if tags.len() > 1 {
                balancer == Some(expected_target.as_str())
            } else {
                outbound == Some(expected_target.as_str())
            };
            let routed_to_blackhole = outbound.is_some_and(|tag| blackhole_tags.contains(tag))
                || balancer.is_some_and(|tag| blackhole_balancers.contains(tag));
            if !routed_to_expected && !routed_to_blackhole {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "client-facing Xray inbound has a route outside the eligible worker pool",
                ));
            }
            if routed_to_expected && is_unconditional_inbound_route(rule) {
                has_worker_catch_all = true;
                catch_all_positions.push(position);
            }
        }
        if !has_worker_catch_all {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "client-facing Xray inbound lacks its unconditional shared worker route",
            ));
        }
    }
    let private_rule = rules.iter().find(|rule| {
        string_property(rule, "outboundTag") == Some("blocked")
            && private_destination_ranges().iter().all(|range| {
                string_array_property(rule, "ip").is_ok_and(|ips| ips.iter().any(|ip| ip == range))
            })
            && proxy_tags.iter().all(|tag| {
                string_array_property(rule, "inboundTag")
                    .is_ok_and(|tags| tags.iter().any(|candidate| candidate == tag))
            })
    });
    let Some(private_rule) = private_rule else {
        return Err(invalid_xray(
            "client-facing inbounds lack private, loopback, and link-local destination blocks",
        ));
    };
    let private_rule_position = rules
        .iter()
        .position(|rule| rule == private_rule)
        .unwrap_or(usize::MAX);
    if catch_all_positions
        .iter()
        .any(|position| private_rule_position >= *position)
    {
        return Err(invalid_xray(
            "private destination blocks must precede shared worker routes",
        ));
    }
    for catch_all in catch_all_positions.iter().copied() {
        for rule in rules.iter().take(catch_all) {
            if !string_array_property(rule, "inboundTag")?.is_empty() {
                continue;
            }
            let outbound = string_property(rule, "outboundTag");
            let balancer = string_property(rule, "balancerTag");
            let safe_target = outbound.is_some_and(|target| blackhole_tags.contains(target))
                || balancer.is_some_and(|target| blackhole_balancers.contains(target))
                || (tags.len() == 1 && outbound == Some(expected_target.as_str()))
                || (tags.len() > 1 && balancer == Some(expected_target.as_str()))
                || (tags.is_empty() && outbound == Some(expected_target.as_str()));
            if !safe_target {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unscoped route can bypass the shared worker pool",
                ));
            }
        }
    }
    if tags.len() > 1 {
        let balancers = property_array(routing, "balancers", "routing.balancers")?;
        let end = matching(routing, balancers, '[', ']')?;
        let objects = array_objects(&routing[balancers + 1..end])?;
        let pool = objects
            .iter()
            .find(|object| string_property(object, "tag") == Some("tor-shared-pool"))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "shared Xray balancer missing")
            })?;
        if direct_string_property(pool, "fallbackTag")? != Some("blocked") {
            return Err(invalid_xray(
                "shared Xray balancer must use the blocked fallback",
            ));
        }
        let selector = property_array(pool, "selector", "routing.balancers[].selector")?;
        let selector_end = matching(pool, selector, '[', ']')?;
        let selected = pool[selector + 1..selector_end]
            .split(',')
            .map(|value| value.trim().trim_matches('"'))
            .filter(|value| !value.is_empty())
            .collect::<std::collections::BTreeSet<_>>();
        let expected = tags
            .iter()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        if selected != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "shared Xray balancer selector mismatch",
            ));
        }
    }
    Ok(())
}

pub fn validate_custom_worker_config(path: &Path, workers: &[(usize, u16)]) -> io::Result<()> {
    let text = fs::read_to_string(path)?;
    let start = property_array(&text, "outbounds", "outbounds")?;
    let end = matching(&text, start, '[', ']')?;
    let outbound_objects = array_objects(&text[start + 1..end])?;
    let expected = workers
        .iter()
        .map(|worker| worker.0)
        .collect::<std::collections::BTreeSet<_>>();
    let actual = outbound_objects
        .iter()
        .filter_map(|object| string_property(object, "tag").and_then(custom_worker_tag_id))
        .collect::<std::collections::BTreeSet<_>>();
    if actual != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "generated Xray custom serving outbounds do not match eligible workers",
        ));
    }
    for (id, port) in workers {
        let tag = format!("tor-{id}");
        let outbound = outbound_objects
            .iter()
            .find(|object| string_property(object, "tag") == Some(tag.as_str()))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("generated Xray config missing custom serving worker {id}"),
                )
            })?;
        if !matches!(*id, 1..=10) || *port != 19059 + *id as u16 || !has_port_value(outbound, *port)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("generated Xray config missing custom serving worker {id}"),
            ));
        }
    }
    let routing = property_object(&text, "routing", "routing")?;
    let routing_end = matching(&text, routing, '{', '}')?;
    let routing_object = &text[routing..=routing_end];
    let rules = property_array(routing_object, "rules", "routing.rules")?;
    let rules_end = matching(routing_object, rules, '[', ']')?;
    let route_text = &routing_object[rules + 1..rules_end];
    if workers.is_empty() {
        if !route_text.contains("\"outboundTag\":\"blocked\"") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "empty custom pool does not route to blocked outbound",
            ));
        }
        if !outbound_objects.iter().any(|object| {
            string_property(object, "tag") == Some("blocked")
                && string_property(object, "protocol") == Some("blackhole")
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "empty custom pool does not use a blackhole blocked outbound",
            ));
        }
    } else if !route_text.contains("\"balancerTag\":\"tor-pool\"") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "custom serving route does not reference tor-pool",
        ));
    }
    let balancers = match property_array(routing_object, "balancers", "routing.balancers") {
        Ok(start) => {
            let end = matching(routing_object, start, '[', ']')?;
            array_objects(&routing_object[start + 1..end])?
        }
        Err(_) => Vec::new(),
    };
    let pool = balancers
        .iter()
        .find(|object| string_property(object, "tag") == Some("tor-pool"));
    if workers.is_empty() {
        if pool.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "empty custom pool retains tor-pool balancer",
            ));
        }
    } else {
        let pool = pool.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "custom serving balancer 'tor-pool' missing",
            )
        })?;
        let selector = property_array(pool, "selector", "routing.balancers[].selector")?;
        let selector_end = matching(pool, selector, '[', ']')?;
        let selected = pool[selector + 1..selector_end]
            .split(',')
            .map(|item| item.trim().trim_matches('"'))
            .filter(|item| !item.is_empty())
            .collect::<std::collections::BTreeSet<_>>();
        let expected = workers
            .iter()
            .map(|(id, _)| format!("tor-{id}"))
            .collect::<std::collections::BTreeSet<_>>();
        if selected != expected.iter().map(String::as_str).collect() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "tor-pool selector does not match eligible serving workers",
            ));
        }
    }
    Ok(())
}
fn property_array(text: &str, key: &str, field: &str) -> io::Result<usize> {
    let at = text.find(&format!("\"{key}\"")).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray required array '{field}' missing"),
        )
    })?;
    let colon = text[at..].find(':').map(|n| at + n + 1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray field '{field}' malformed"),
        )
    })?;
    let value = text[colon..].trim_start();
    if !value.starts_with('[') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray field '{field}' must be an array"),
        ));
    }
    Ok(text.len() - value.len())
}

fn property_object(text: &str, key: &str, field: &str) -> io::Result<usize> {
    let at = text.find(&format!("\"{key}\"")).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray required object '{field}' missing"),
        )
    })?;
    let colon = text[at..].find(':').map(|n| at + n + 1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray field '{field}' malformed"),
        )
    })?;
    let value = text[colon..].trim_start();
    if !value.starts_with('{') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray field '{field}' must be an object"),
        ));
    }
    Ok(text.len() - value.len())
}

fn string_property<'a>(object: &'a str, key: &str) -> Option<&'a str> {
    let at = object.find(&format!("\"{key}\""))?;
    let colon = object[at..].find(':')? + at + 1;
    let value = object[colon..].trim_start();
    let value = value.strip_prefix('"')?;
    let end = value.find('"')?;
    Some(&value[..end])
}

fn direct_property_value<'a>(object: &'a str, key: &str) -> io::Result<Option<(usize, &'a str)>> {
    let leading = object.len() - object.trim_start().len();
    let object = &object[leading..];
    let bytes = object.as_bytes();
    if bytes.first() != Some(&b'{') {
        return Err(invalid_xray("Xray JSON object expected"));
    }
    let mut cursor = 1;
    let mut found = None;
    loop {
        skip_json_space(bytes, &mut cursor);
        if bytes.get(cursor) == Some(&b'}') {
            break;
        }
        if bytes.get(cursor) != Some(&b'"') {
            return Err(invalid_xray("Xray JSON object key malformed"));
        }
        let key_start = cursor + 1;
        let key_end = json_string_end(bytes, cursor)?;
        let actual_key = &object[key_start..key_end];
        cursor = key_end + 1;
        skip_json_space(bytes, &mut cursor);
        if bytes.get(cursor) != Some(&b':') {
            return Err(invalid_xray("Xray JSON object separator malformed"));
        }
        cursor += 1;
        skip_json_space(bytes, &mut cursor);
        let value_start = cursor;
        let value_end = json_value_end(object, cursor)?;
        if actual_key == key {
            if found.is_some() {
                return Err(invalid_xray("duplicate Xray object field"));
            }
            found = Some((leading + value_start, &object[value_start..value_end]));
        }
        cursor = value_end;
        skip_json_space(bytes, &mut cursor);
        match bytes.get(cursor) {
            Some(b',') => {
                cursor += 1;
                skip_json_space(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b'}') {
                    return Err(invalid_xray("Xray JSON object has a trailing separator"));
                }
            }
            Some(b'}') => break,
            _ => return Err(invalid_xray("Xray JSON object terminator malformed")),
        }
    }
    Ok(found)
}

fn skip_json_space(bytes: &[u8], cursor: &mut usize) {
    while bytes.get(*cursor).is_some_and(u8::is_ascii_whitespace) {
        *cursor += 1;
    }
}

fn json_string_end(bytes: &[u8], quote: usize) -> io::Result<usize> {
    let mut cursor = quote + 1;
    let mut escaped = false;
    while let Some(byte) = bytes.get(cursor) {
        if escaped {
            escaped = false;
        } else if *byte == b'\\' {
            escaped = true;
        } else if *byte == b'"' {
            return Ok(cursor);
        }
        cursor += 1;
    }
    Err(invalid_xray("Xray JSON string is unterminated"))
}

fn json_value_end(object: &str, start: usize) -> io::Result<usize> {
    let bytes = object.as_bytes();
    match bytes.get(start) {
        Some(b'"') => Ok(json_string_end(bytes, start)? + 1),
        Some(b'{') => Ok(matching(object, start, '{', '}')? + 1),
        Some(b'[') => Ok(matching(object, start, '[', ']')? + 1),
        Some(_) => {
            let end = object[start..]
                .find([',', '}'])
                .map(|offset| start + offset)
                .unwrap_or(object.len());
            let trimmed = object[start..end].trim_end();
            if trimmed.is_empty() {
                Err(invalid_xray("Xray JSON value is empty"))
            } else {
                Ok(start + trimmed.len())
            }
        }
        None => Err(invalid_xray("Xray JSON value is missing")),
    }
}

fn direct_string_property<'a>(object: &'a str, key: &str) -> io::Result<Option<&'a str>> {
    let Some((_, raw)) = direct_property_value(object, key)? else {
        return Ok(None);
    };
    let raw = raw.trim();
    if !raw.starts_with('"') || !raw.ends_with('"') || raw.len() < 2 {
        return Err(invalid_xray("Xray string field has invalid type"));
    }
    Ok(Some(&raw[1..raw.len() - 1]))
}

fn direct_array_property_slice<'a>(object: &'a str, key: &str) -> io::Result<&'a str> {
    let (_, raw) = direct_property_value(object, key)?
        .ok_or_else(|| invalid_xray("required Xray array is missing"))?;
    let raw = raw.trim();
    if !raw.starts_with('[') {
        return Err(invalid_xray("Xray field must be an array"));
    }
    let end = matching(raw, 0, '[', ']')?;
    Ok(&raw[1..end])
}

fn direct_object_property_slice<'a>(object: &'a str, key: &str) -> io::Result<&'a str> {
    let (_, raw) = direct_property_value(object, key)?
        .ok_or_else(|| invalid_xray("required Xray object is missing"))?;
    let raw = raw.trim();
    if !raw.starts_with('{') {
        return Err(invalid_xray("Xray field must be an object"));
    }
    matching(raw, 0, '{', '}')?;
    Ok(raw)
}

fn direct_array_property_range(object: &str, key: &str) -> io::Result<(usize, usize)> {
    let (offset, raw) = direct_property_value(object, key)?
        .ok_or_else(|| invalid_xray("required Xray array is missing"))?;
    if !raw.starts_with('[') {
        return Err(invalid_xray("Xray field must be an array"));
    }
    Ok((offset, offset + matching(raw, 0, '[', ']')?))
}

fn direct_object_property_range(object: &str, key: &str) -> io::Result<(usize, usize)> {
    let (offset, raw) = direct_property_value(object, key)?
        .ok_or_else(|| invalid_xray("required Xray object is missing"))?;
    if !raw.starts_with('{') {
        return Err(invalid_xray("Xray field must be an object"));
    }
    Ok((offset, offset + matching(raw, 0, '{', '}')?))
}

fn string_array_property(object: &str, key: &str) -> io::Result<Vec<String>> {
    if !object.contains(&format!("\"{key}\"")) {
        return Ok(Vec::new());
    }
    let start = property_array(object, key, key)?;
    let end = matching(object, start, '[', ']')?;
    let mut values = Vec::new();
    let mut chars = object[start + 1..end].char_indices().peekable();
    while let Some((offset, ch)) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut value = String::new();
        let mut escaped = false;
        let mut closed = false;
        for (_, ch) in chars.by_ref() {
            if escaped {
                value.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                closed = true;
                break;
            } else {
                value.push(ch);
            }
        }
        if !closed {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Xray field '{key}' contains an unterminated string"),
            ));
        }
        values.push(value);
        let _ = offset;
    }
    Ok(values)
}

fn json_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct InboundAddress {
    ip: IpAddr,
    ports: (u16, u16),
}

/// Allowlisted listener metadata. Authentication material and arbitrary tags are omitted.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfiguredListener {
    pub protocol: &'static str,
    pub listen: IpAddr,
    pub port_start: u16,
    pub port_end: u16,
    pub internal: bool,
}

pub(crate) fn configured_listeners(
    text: &str,
    policy: InboundValidationPolicy,
) -> io::Result<Vec<ConfiguredListener>> {
    validate_shared_proxy_inbounds(text, policy)?;
    let objects = array_object_slices(direct_array_property_slice(text, "inbounds")?)?;
    if objects.len() > 128 {
        return Err(invalid_xray("too many listeners"));
    }
    let mut fallback_destinations = Vec::new();
    for inbound in &objects {
        if let Ok(settings) = direct_object_property_slice(inbound, "settings") {
            if direct_property_value(settings, "fallbacks")?.is_some() {
                for fallback in
                    array_object_slices(direct_array_property_slice(settings, "fallbacks")?)?
                {
                    let raw = raw_property(fallback, "dest")
                        .ok_or_else(|| invalid_xray("missing fallback destination"))?;
                    fallback_destinations.push(parse_loopback_destination(raw)?);
                }
            }
        }
    }
    objects
        .into_iter()
        .map(|inbound| {
            let protocol = match direct_string_property(inbound, "protocol")? {
                Some("vless") => "vless",
                Some("http") => "http",
                Some("socks") => "socks",
                Some("mixed") => "mixed",
                Some("dokodemo-door") => "dokodemo-door",
                _ => return Err(invalid_xray("unsupported listener")),
            };
            let address = parse_inbound_address(inbound, policy)?;
            let internal = protocol == "dokodemo-door"
                || fallback_destinations.iter().any(|(ip, port)| {
                    *ip == address.ip && (address.ports.0..=address.ports.1).contains(port)
                });
            Ok(ConfiguredListener {
                protocol,
                listen: address.ip,
                port_start: address.ports.0,
                port_end: address.ports.1,
                internal,
            })
        })
        .collect()
}

fn validate_shared_proxy_inbounds(
    text: &str,
    policy: InboundValidationPolicy,
) -> io::Result<std::collections::BTreeSet<String>> {
    let inbound_objects = array_object_slices(direct_array_property_slice(text, "inbounds")?)?;
    if inbound_objects.is_empty() {
        return Err(invalid_xray("inbounds must contain tagged listeners"));
    }

    let mut tags = std::collections::HashSet::new();
    let mut proxy_tags = std::collections::BTreeSet::new();
    let mut listeners = Vec::with_capacity(inbound_objects.len());
    let mut parsed = Vec::with_capacity(inbound_objects.len());

    for inbound in &inbound_objects {
        let tag = direct_string_property(inbound, "tag")?
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| invalid_xray("inbound tag is missing or empty"))?;
        if tag.contains('\\') {
            return Err(invalid_xray("inbound tag uses unsupported escaping"));
        }
        if !tags.insert(tag.to_string()) {
            return Err(invalid_xray("inbound tags must be unique"));
        }
        let protocol = direct_string_property(inbound, "protocol")?
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| invalid_xray("inbound protocol is missing or empty"))?;
        let address = parse_inbound_address(inbound, policy)?;
        listeners.push((protocol.to_string(), address));
        parsed.push((tag.to_string(), protocol.to_string(), address));
    }

    let fallback_listeners = listeners
        .iter()
        .filter(|(protocol, _)| matches!(protocol.as_str(), "http" | "socks" | "mixed" | "vless"))
        .cloned()
        .collect::<Vec<_>>();
    for (inbound, (tag, protocol, address)) in inbound_objects.iter().zip(parsed.iter()) {
        match protocol.as_str() {
            "http" | "socks" | "mixed" | "vless" => {
                let settings = direct_object_property_slice(inbound, "settings")?;
                let authenticated = validate_proxy_auth(protocol, settings)?;
                if !authenticated
                    && !(policy.allow_unauthenticated_loopback_tests && address.ip.is_loopback())
                {
                    return Err(invalid_xray(
                        "client-facing inbound authentication is required",
                    ));
                }
                proxy_tags.insert(tag.clone());
                if protocol == "mixed"
                    && raw_property(settings, "udp").is_none_or(|value| value.trim() != "false")
                {
                    return Err(invalid_xray(
                        "mixed inbound UDP forwarding must be disabled",
                    ));
                }
                validate_fallbacks(settings, &fallback_listeners, *address)?;
                if protocol == "vless" && direct_property_value(settings, "fallbacks")?.is_some() {
                    validate_vless_tls_http_fallback(inbound, settings)?;
                }
            }
            "dokodemo-door" if tag == "chetor-api" && address.ip.is_loopback() => {}
            _ => {
                return Err(invalid_xray(
                    "unsupported Xray inbound type or unsafe API listener",
                ));
            }
        }
    }
    if proxy_tags.is_empty() {
        return Err(invalid_xray(
            "at least one client-facing proxy inbound is required",
        ));
    }
    Ok(proxy_tags)
}

fn parse_inbound_address(
    inbound: &str,
    policy: InboundValidationPolicy,
) -> io::Result<InboundAddress> {
    let listen = direct_string_property(inbound, "listen")?
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| invalid_xray("inbound listener address is missing or empty"))?;
    let ip = if listen.eq_ignore_ascii_case("localhost") {
        IpAddr::from([127, 0, 0, 1])
    } else {
        listen
            .parse::<IpAddr>()
            .map_err(|_| invalid_xray("inbound listener address must be an IP or localhost"))?
    };
    if ip.is_unspecified() && !policy.allow_wildcard_listeners {
        return Err(invalid_xray(
            "wildcard listener requires explicit deployment permission",
        ));
    }
    let raw_port = raw_property(inbound, "port")
        .ok_or_else(|| invalid_xray("inbound listener port is missing"))?;
    let port_text = raw_port.trim().trim_matches('"');
    let ports = if let Some((first, last)) = port_text.split_once('-') {
        let first = first
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or_else(|| invalid_xray("inbound listener port is invalid"))?;
        let last = last
            .parse::<u16>()
            .ok()
            .filter(|port| *port >= first)
            .ok_or_else(|| invalid_xray("inbound listener port range is invalid"))?;
        (first, last)
    } else {
        let port = port_text
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or_else(|| invalid_xray("inbound listener port is invalid"))?;
        (port, port)
    };
    Ok(InboundAddress { ip, ports })
}

fn validate_proxy_auth(protocol: &str, settings: &str) -> io::Result<bool> {
    match protocol {
        "http" => {
            let accounts = account_array(settings, "accounts", "users")?;
            validate_user_password_accounts(accounts)
        }
        "socks" | "mixed" => {
            let auth = direct_string_property(settings, "auth")?;
            match auth {
                Some("password") => {}
                Some("noauth") | None => return Ok(false),
                Some(_) => return Err(invalid_xray("SOCKS inbound auth must be password")),
            }
            let accounts = account_array(settings, "accounts", "users")?;
            validate_user_password_accounts(accounts)
        }
        "vless" => {
            let clients = account_array(settings, "clients", "users")?;
            let Some(clients) = clients else {
                return Ok(false);
            };
            if clients.is_empty() {
                return Ok(false);
            }
            if clients.iter().any(|client| {
                direct_string_property(client, "id")
                    .ok()
                    .flatten()
                    .is_none_or(|id| !valid_uuid(id))
            }) {
                return Err(invalid_xray(
                    "VLESS client credentials are missing or invalid",
                ));
            }
            Ok(true)
        }
        _ => Err(invalid_xray("unsupported client-facing Xray protocol")),
    }
}

fn account_array<'a>(
    settings: &'a str,
    primary: &str,
    fallback: &str,
) -> io::Result<Option<Vec<&'a str>>> {
    let key = if direct_property_value(settings, primary)?.is_some() {
        primary
    } else if direct_property_value(settings, fallback)?.is_some() {
        fallback
    } else {
        return Ok(None);
    };
    Ok(Some(array_object_slices(direct_array_property_slice(
        settings, key,
    )?)?))
}

fn validate_user_password_accounts(accounts: Option<Vec<&str>>) -> io::Result<bool> {
    let Some(accounts) = accounts else {
        return Ok(false);
    };
    if accounts.is_empty()
        || accounts.iter().any(|account| {
            direct_string_property(account, "user")
                .ok()
                .flatten()
                .is_none_or(|value| value.trim().is_empty())
                || direct_string_property(account, "pass")
                    .ok()
                    .flatten()
                    .is_none_or(|value| value.trim().is_empty())
        })
    {
        return Err(invalid_xray("proxy username and password must be nonempty"));
    }
    Ok(true)
}

fn validate_fallbacks(
    settings: &str,
    listeners: &[(String, InboundAddress)],
    source: InboundAddress,
) -> io::Result<()> {
    if direct_property_value(settings, "fallbacks")?.is_none() {
        return Ok(());
    }
    for fallback in array_object_slices(direct_array_property_slice(settings, "fallbacks")?)? {
        let raw = raw_property(fallback, "dest")
            .ok_or_else(|| invalid_xray("protocol fallback destination is missing"))?;
        let (ip, port) = parse_loopback_destination(raw)?;
        let has_loopback_listener = listeners.iter().any(|(protocol, listener)| {
            protocol == "http"
                && listener.ip.is_loopback()
                && *listener != source
                && (listener.ports.0..=listener.ports.1).contains(&port)
                && listener.ip == ip
        });
        if !has_loopback_listener {
            return Err(invalid_xray(
                "protocol fallback must target a declared loopback listener",
            ));
        }
    }
    Ok(())
}

fn validate_vless_tls_http_fallback(inbound: &str, settings: &str) -> io::Result<()> {
    let stream = direct_object_property_slice(inbound, "streamSettings")?;
    if direct_string_property(stream, "network")? != Some("tcp")
        || direct_string_property(stream, "security")? != Some("tls")
    {
        return Err(invalid_xray(
            "HTTP protocol fallback requires VLESS TCP with TLS",
        ));
    }
    let tls = direct_object_property_slice(stream, "tlsSettings")?;
    if !string_array_property(tls, "alpn")?
        .iter()
        .any(|alpn| alpn == "http/1.1")
    {
        return Err(invalid_xray(
            "VLESS TLS listener must offer ALPN http/1.1 for HTTPS CONNECT",
        ));
    }
    let certificates = array_object_slices(direct_array_property_slice(tls, "certificates")?)?;
    let has_material = |object: &str, field: &str| {
        direct_property_value(object, field)
            .ok()
            .flatten()
            .is_some_and(|(_, value)| {
                let value = value.trim();
                value != "\"\"" && value != "[]" && !value.is_empty()
            })
    };
    if certificates.is_empty()
        || certificates.iter().any(|certificate| {
            (!has_material(certificate, "certificate")
                && !has_material(certificate, "certificateFile"))
                || (!has_material(certificate, "key") && !has_material(certificate, "keyFile"))
        })
    {
        return Err(invalid_xray(
            "VLESS TLS fallback requires certificate and key material",
        ));
    }
    let fallbacks = array_object_slices(direct_array_property_slice(settings, "fallbacks")?)?;
    if fallbacks.is_empty()
        || fallbacks.iter().any(|fallback| {
            direct_string_property(fallback, "alpn").ok().flatten() != Some("http/1.1")
        })
    {
        return Err(invalid_xray(
            "HTTPS CONNECT fallback requires ALPN http/1.1",
        ));
    }
    Ok(())
}

fn private_destination_ranges() -> &'static [&'static str] {
    &[
        "0.0.0.0/8",
        "10.0.0.0/8",
        "100.64.0.0/10",
        "127.0.0.0/8",
        "169.254.0.0/16",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "::1/128",
        "fc00::/7",
        "fe80::/10",
    ]
}

fn parse_loopback_destination(raw: &str) -> io::Result<(IpAddr, u16)> {
    let value = raw.trim();
    if value.starts_with('"') && value.ends_with('"') {
        let value = &value[1..value.len() - 1];
        if let Ok(port) = value.parse::<u16>() {
            if port != 0 {
                return Ok((IpAddr::from([127, 0, 0, 1]), port));
            }
        }
        if let Ok(socket) = value.parse::<SocketAddr>() {
            if socket.ip().is_loopback() && socket.port() != 0 {
                return Ok((socket.ip(), socket.port()));
            }
        }
        if let Some(port) = value
            .strip_prefix("localhost:")
            .and_then(|port| port.parse::<u16>().ok())
        {
            if port != 0 {
                return Ok((IpAddr::from([127, 0, 0, 1]), port));
            }
        }
    } else if let Ok(port) = value.parse::<u16>() {
        if port != 0 {
            return Ok((IpAddr::from([127, 0, 0, 1]), port));
        }
    }
    Err(invalid_xray(
        "protocol fallback destination must be loopback-only",
    ))
}

fn valid_uuid(value: &str) -> bool {
    let parts = value.split('-').collect::<Vec<_>>();
    parts.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(parts).all(|(expected, part)| {
            part.len() == *expected && part.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

fn collect_blackhole_balancer_tags(
    balancers: &[String],
    blackhole_tags: &std::collections::HashSet<String>,
) -> io::Result<std::collections::HashSet<String>> {
    let mut tags = std::collections::HashSet::new();
    for balancer in balancers {
        if direct_property_value(balancer, "selector")?.is_none() {
            continue;
        }
        let selector = string_array_property(balancer, "selector")?;
        if !selector.is_empty() && selector.iter().all(|tag| blackhole_tags.contains(tag)) {
            if let Some(tag) = string_property(balancer, "tag") {
                tags.insert(tag.to_string());
            }
        }
    }
    Ok(tags)
}

fn raw_property<'a>(object: &'a str, key: &str) -> Option<&'a str> {
    let (_, value) = direct_property_value(object, key).ok()??;
    Some(value)
}

fn array_object_slices(array: &str) -> io::Result<Vec<&str>> {
    let mut rest = array.trim();
    let mut objects = Vec::new();
    while !rest.is_empty() {
        if !rest.starts_with('{') {
            return Err(invalid_xray("Xray array entries must be objects"));
        }
        let end = matching(rest, 0, '{', '}')?;
        objects.push(&rest[..=end]);
        rest = rest[end + 1..].trim_start();
        if rest.is_empty() {
            break;
        }
        if !rest.starts_with(',') {
            return Err(invalid_xray("Xray object array is malformed"));
        }
        rest = rest[1..].trim_start();
        if rest.is_empty() {
            return Err(invalid_xray("Xray object array has a trailing separator"));
        }
    }
    Ok(objects)
}

fn is_unconditional_inbound_route(rule: &str) -> bool {
    ![
        "ip", "domain", "source", "port", "network", "user", "protocol",
    ]
    .iter()
    .any(|field| direct_property_value(rule, field).is_ok_and(|value| value.is_some()))
}

fn invalid_xray(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn custom_worker_tag_id(tag: &str) -> Option<usize> {
    tag.strip_prefix("tor-")?.parse().ok()
}

fn contains_custom_worker_tag(text: &str) -> bool {
    text.match_indices("tor-").any(|(at, _)| {
        text[at + 4..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit() || ch == '"')
    })
}

fn set_string_property(object: &mut String, key: &str, value: &str) -> io::Result<()> {
    let at = object.find(&format!("\"{key}\"")).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray object field '{key}' missing"),
        )
    })?;
    let colon = object[at..].find(':').map(|n| at + n + 1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray object field '{key}' malformed"),
        )
    })?;
    let open = object[colon..]
        .find('"')
        .map(|n| colon + n)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Xray object field '{key}' must be a string"),
            )
        })?;
    let close = object[open + 1..]
        .find('"')
        .map(|n| open + 1 + n)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Xray object field '{key}' unterminated"),
            )
        })?;
    object.replace_range(open + 1..close, value);
    Ok(())
}

fn replace_array_property(object: &mut String, key: &str, contents: &str) -> io::Result<()> {
    let start = property_array(object, key, key)?;
    let end = matching(object, start, '[', ']')?;
    object.replace_range(start..=end, contents);
    Ok(())
}

fn replace_or_add_array_property(object: &mut String, key: &str, value: &str) -> io::Result<()> {
    match property_array(object, key, key) {
        Ok(start) => {
            let end = matching(object, start, '[', ']')?;
            object.replace_range(start..=end, value);
        }
        Err(_) if object.contains(&format!("\"{key}\"")) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Xray field '{key}' malformed"),
            ));
        }
        Err(_) => {
            let close = matching(object, 0, '{', '}')?;
            let prefix = if object[..close].trim_end().ends_with('{') {
                ""
            } else {
                ","
            };
            object.insert_str(close, &format!("{prefix}\"{key}\":{value}"));
        }
    }
    Ok(())
}

fn replace_or_add_string_property(object: &mut String, key: &str, value: &str) -> io::Result<()> {
    if direct_property_value(object, key)?.is_some() {
        return set_string_property(object, key, value);
    }
    let close = matching(object, 0, '{', '}')?;
    let prefix = if object[..close].trim_end().ends_with('{') {
        ""
    } else {
        ","
    };
    object.insert_str(close, &format!("{prefix}\"{key}\":\"{value}\""));
    Ok(())
}

fn write_private_config(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, path)
}

fn set_route_target(rule: &mut String, balancer: bool, target: &str) {
    remove_string_field(rule, "balancerTag");
    remove_string_field(rule, "outboundTag");
    let key = if balancer {
        "balancerTag"
    } else {
        "outboundTag"
    };
    let insertion = rule.rfind('}').unwrap_or(rule.len());
    let prefix = if rule[..insertion].trim_end().ends_with('{') {
        ""
    } else {
        ","
    };
    rule.insert_str(insertion, &format!("{prefix}\"{key}\":\"{target}\""));
}

fn remove_string_field(object: &mut String, key: &str) {
    let Some(key_at) = object.find(&format!("\"{key}\"")) else {
        return;
    };
    let Some(colon_rel) = object[key_at..].find(':') else {
        return;
    };
    let value_start = key_at + colon_rel + 1;
    let Some(open_rel) = object[value_start..].find('"') else {
        return;
    };
    let open = value_start + open_rel;
    let mut escaped = false;
    let Some(close_rel) = object[open + 1..].char_indices().find_map(|(offset, ch)| {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(offset);
        }
        None
    }) else {
        return;
    };
    let value_end = open + close_rel + 2;
    if let Some(comma) = object[..key_at].rfind(',') {
        object.replace_range(comma..value_end, "");
    } else if let Some(comma_rel) = object[value_end..].find(',') {
        object.replace_range(key_at..value_end + comma_rel + 1, "");
    } else {
        object.replace_range(key_at..value_end, "");
    }
}
fn array_objects(array: &str) -> io::Result<Vec<String>> {
    let mut result = Vec::new();
    let mut start = None;
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escape = false;
    for (i, ch) in array.char_indices() {
        if quoted {
            if escape {
                escape = false
            } else if ch == '\\' {
                escape = true
            } else if ch == '"' {
                quoted = false
            };
            continue;
        }
        if ch == '"' {
            quoted = true;
            continue;
        }
        if ch == '{' {
            if depth == 0 {
                start = Some(i);
            }
            depth += 1;
        }
        if ch == '}' {
            depth -= 1;
            if depth == 0 {
                result.push(array[start.take().unwrap()..=i].to_string());
            }
        }
    }
    if depth != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "malformed Xray outbound array",
        ));
    }
    Ok(result)
}
pub fn enable_local_api(path: &Path) -> io::Result<()> {
    let mut text = fs::read_to_string(path)?;
    if text.contains("\"chetor-api\"") {
        return Ok(());
    }
    if text.contains("\"api\"") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "existing Xray API configuration requires manual merge",
        ));
    }
    let inbound = r#"{"tag":"chetor-api","listen":"127.0.0.1","port":10085,"protocol":"dokodemo-door","settings":{"address":"127.0.0.1"}}"#;
    insert_array(&mut text, "inbounds", inbound, false)?;
    let rule = r#"{"type":"field","inboundTag":["chetor-api"],"outboundTag":"chetor-api"}"#;
    insert_array(&mut text, "rules", rule, true)?;
    let root_open = text
        .find('{')
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Xray root object missing"))?;
    let root_close = matching(&text, root_open, '{', '}')?;
    let has_root_members = !text[root_open + 1..root_close].trim().is_empty();
    let api = r#""api":{"tag":"chetor-api","services":["HandlerService","RoutingService"]}"#;
    let addition = if has_root_members {
        format!(",{api}")
    } else {
        api.to_string()
    };
    text.insert_str(root_close, &addition);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, path)
}
fn insert_array(text: &mut String, key: &str, value: &str, prepend: bool) -> io::Result<()> {
    let key_at = text.find(&format!("\"{key}\"")).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Xray {key} array missing"),
        )
    })?;
    let open = key_at
        + text[key_at..]
            .find('[')
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Xray array missing"))?;
    let close = matching(text, open, '[', ']')?;
    let nonempty = text[open + 1..close].trim().len() > 0;
    let insertion = if prepend { open + 1 } else { close };
    let addition = if prepend {
        format!("{value}{}", if nonempty { "," } else { "" })
    } else {
        format!("{}{value}", if nonempty { "," } else { "" })
    };
    text.insert_str(insertion, &addition);
    Ok(())
}
fn matching(text: &str, open: usize, left: char, right: char) -> io::Result<usize> {
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escape = false;
    for (off, ch) in text[open..].char_indices() {
        if quoted {
            if escape {
                escape = false
            } else if ch == '\\' {
                escape = true
            } else if ch == '"' {
                quoted = false
            }
            continue;
        }
        if ch == '"' {
            quoted = true
        } else if ch == left {
            depth += 1
        } else if ch == right {
            depth -= 1;
            if depth == 0 {
                return Ok(open + off);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "unterminated Xray JSON structure",
    ))
}
fn has_port_value(text: &str, port: u16) -> bool {
    let mut rest = text;
    while let Some(index) = rest.find("\"port\"") {
        rest = &rest[index + 6..];
        let Some(colon) = rest.find(':') else {
            return false;
        };
        rest = rest[colon + 1..].trim_start();
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && rest[..digits].parse::<u16>().ok() == Some(port) {
            return true;
        }
        if digits > 0 {
            rest = &rest[digits..];
        }
    }
    false
}
pub fn selected_backend(serving_workers: usize) -> Option<String> {
    let out = Command::new("xray")
        .args([
            "api",
            "bi",
            "--server=127.0.0.1:10085",
            "-timeout",
            "1",
            "tor-pool",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let body = String::from_utf8_lossy(&out.stdout);
    let lower = body.to_ascii_lowercase();
    let marker = lower.find("select")?;
    let tail = &lower[marker..];
    (1..=serving_workers)
        .rev()
        .map(|id| format!("tor-{id}"))
        .find(|tag| tail.contains(tag))
}
pub fn validate(path: &Path) -> bool {
    Command::new("xray")
        .args(["run", "-test", "-config"])
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
#[cfg(test)]
mod tests {
    use super::*;

    fn test_inbound(tag: &str, listen: &str, port: u16, protocol: &str, settings: &str) -> String {
        format!(
            r#"{{"tag":"{tag}","listen":"{listen}","port":{port},"protocol":"{protocol}","settings":{settings}}}"#
        )
    }

    fn valid_proxy_inbound(protocol: &str) -> String {
        let settings = match protocol {
            "http" => r#"{"users":[{"user":"synthetic-user","pass":"synthetic-password"}]}"#,
            "socks" => {
                r#"{"auth":"password","users":[{"user":"synthetic-user","pass":"synthetic-password"}]}"#
            }
            "mixed" => {
                r#"{"auth":"password","users":[{"user":"synthetic-user","pass":"synthetic-password"}],"udp":false}"#
            }
            "vless" => {
                r#"{"clients":[{"id":"00000000-0000-4000-8000-000000000001"}],"decryption":"none"}"#
            }
            _ => unreachable!(),
        };
        test_inbound("proxy-in", "10.20.30.40", 21080, protocol, settings)
    }

    fn inbound_document(inbounds: &[String]) -> String {
        format!("{{\"inbounds\":[{}]}}", inbounds.join(","))
    }

    #[test]
    fn shared_inbound_validation_accepts_authenticated_http_socks_mixed_and_vless() {
        for protocol in ["http", "socks", "mixed", "vless"] {
            let text = inbound_document(&[valid_proxy_inbound(protocol)]);
            assert!(
                validate_shared_proxy_inbounds(&text, InboundValidationPolicy::default()).is_ok(),
                "{protocol} should pass with synthetic credentials"
            );
        }
    }

    #[test]
    fn shared_inbound_validation_reads_root_inbounds_not_nested_decoys() {
        let fake = test_inbound("fake", "0.0.0.0", 1, "http", "{}");
        let real = valid_proxy_inbound("http");
        let text = format!(
            "{{\"metadata\":{{\"inbounds\":[{fake}],\"outbounds\":[{{\"tag\":\"decoy\",\"protocol\":\"freedom\"}}],\"routing\":{{\"rules\":[]}}}},\"inbounds\":[{real}],\"outbounds\":[{{\"tag\":\"blocked\",\"protocol\":\"blackhole\"}}],\"routing\":{{\"rules\":[]}}}}"
        );
        let root = std::env::temp_dir().join(format!("chetor-root-fields-{}", std::process::id()));
        let template = root.join("template.json");
        let output = root.join("runtime.json");
        fs::create_dir_all(&root).unwrap();
        fs::write(&template, text).unwrap();
        let worker = crate::serving::EligibleServingWorker {
            subsystem: crate::serving::WorkerSubsystem::Default,
            id: "direct".into(),
            socks_port: 20000,
        };
        configure_shared_workers(&template, &output, &[worker]).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        let root_outbounds = direct_array_property_slice(&generated, "outbounds").unwrap();
        let root_routing = direct_object_property_slice(&generated, "routing").unwrap();
        assert!(root_outbounds.contains("tor-shared-default-direct"));
        assert!(!root_outbounds.contains("decoy"));
        assert!(root_routing.contains("tor-shared-default-direct"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn shared_inbound_validation_rejects_missing_or_empty_auth_without_leaking_values() {
        let cases = [
            test_inbound("http-in", "10.20.30.40", 21080, "http", "{}"),
            test_inbound(
                "http-in",
                "10.20.30.40",
                21080,
                "http",
                r#"{"users":[{"user":"synthetic-secret-user","pass":" "}]}"#,
            ),
            test_inbound(
                "socks-in",
                "10.20.30.40",
                21080,
                "socks",
                r#"{"auth":"noauth"}"#,
            ),
            test_inbound(
                "mixed-in",
                "10.20.30.40",
                21080,
                "mixed",
                r#"{"auth":"password","udp":false}"#,
            ),
            test_inbound(
                "vless-in",
                "10.20.30.40",
                21080,
                "vless",
                r#"{"clients":[],"decryption":"none"}"#,
            ),
        ];
        for inbound in cases {
            let text = inbound_document(&[inbound]);
            let error = validate_shared_proxy_inbounds(&text, InboundValidationPolicy::default())
                .unwrap_err()
                .to_string();
            assert!(!error.contains("synthetic-secret-user"));
            assert!(!error.contains("synthetic-password"));
        }
    }

    #[test]
    fn shared_inbound_validation_checks_tags_and_listener_addresses() {
        let valid = valid_proxy_inbound("http");
        for text in [
            inbound_document(&[test_inbound(
                " ",
                "127.0.0.1",
                21080,
                "http",
                r#"{"users":[{"user":"u","pass":"p"}]}"#,
            )]),
            r#"{"inbounds":[{"listen":"127.0.0.1","port":21080,"protocol":"http","settings":{"users":[{"user":"u","pass":"p"}]}}]}"#.to_string(),
            inbound_document(&[valid.clone(), valid.clone()]),
            inbound_document(&[test_inbound(
                "proxy-in",
                "",
                21080,
                "http",
                r#"{"users":[{"user":"u","pass":"p"}]}"#,
            )]),
            inbound_document(&[test_inbound(
                "proxy-in",
                "proxy.internal",
                21080,
                "http",
                r#"{"users":[{"user":"u","pass":"p"}]}"#,
            )]),
            inbound_document(&[test_inbound(
                "proxy-in",
                "0.0.0.0",
                21080,
                "http",
                r#"{"users":[{"user":"u","pass":"p"}]}"#,
            )]),
        ] {
            assert!(
                validate_shared_proxy_inbounds(&text, InboundValidationPolicy::default()).is_err()
            );
        }
        let permitted_wildcard = inbound_document(&[test_inbound(
            "proxy-in",
            "0.0.0.0",
            21080,
            "http",
            r#"{"users":[{"user":"u","pass":"p"}]}"#,
        )]);
        assert!(validate_shared_proxy_inbounds(
            &permitted_wildcard,
            InboundValidationPolicy {
                allow_wildcard_listeners: true,
                allow_unauthenticated_loopback_tests: false,
            },
        )
        .is_ok());
    }

    #[test]
    fn unauthenticated_test_inbounds_need_explicit_development_loopback_policy() {
        let loopback = inbound_document(&[
            test_inbound(
                "test-socks-in",
                "127.0.0.1",
                21080,
                "socks",
                r#"{"auth":"noauth"}"#,
            ),
            test_inbound("test-http-in", "localhost", 21081, "http", "{}"),
            test_inbound("test-vless-in", "127.0.0.1", 21082, "vless", "{}"),
        ]);
        let policy = InboundValidationPolicy {
            allow_wildcard_listeners: false,
            allow_unauthenticated_loopback_tests: true,
        };
        assert!(validate_shared_proxy_inbounds(&loopback, policy).is_ok());
        let remote = inbound_document(&[test_inbound(
            "test-in",
            "10.20.30.40",
            21080,
            "socks",
            r#"{"auth":"noauth"}"#,
        )]);
        assert!(validate_shared_proxy_inbounds(&remote, policy).is_err());
        assert!(validate_shared_proxy_inbounds(
            &loopback,
            InboundValidationPolicy::from_deployment_values("production", "false", "true"),
        )
        .is_err());
        assert!(validate_shared_proxy_inbounds(
            &loopback,
            InboundValidationPolicy::from_deployment_values("development", "false", "true"),
        )
        .is_ok());
    }

    #[test]
    fn protocol_fallback_destinations_must_match_loopback_inbounds() {
        let vless = test_inbound(
            "vless-in",
            "10.20.30.40",
            443,
            "vless",
            r#"{"clients":[{"id":"00000000-0000-4000-8000-000000000001"}],"decryption":"none","fallbacks":[{"alpn":"http/1.1","dest":"8.8.8.8:18080"}]}"#,
        );
        let vless = vless.replace(
            "\"settings\":",
            "\"streamSettings\":{\"network\":\"tcp\",\"security\":\"tls\",\"tlsSettings\":{\"alpn\":[\"http/1.1\"],\"certificates\":[{\"certificateFile\":\"fixture-cert\",\"keyFile\":\"fixture-key\"}]}},\"settings\":",
        );
        let http = test_inbound(
            "http-in",
            "127.0.0.1",
            18080,
            "http",
            r#"{"accounts":[{"user":"synthetic-user","pass":"synthetic-password"}]}"#,
        );
        assert!(validate_shared_proxy_inbounds(
            &inbound_document(&[vless.clone(), http.clone()]),
            InboundValidationPolicy::default(),
        )
        .is_err());

        let local_vless = vless.replace("8.8.8.8:18080", "127.0.0.1:18080");
        assert!(validate_shared_proxy_inbounds(
            &inbound_document(&[local_vless.clone(), http]),
            InboundValidationPolicy::default(),
        )
        .is_ok());

        let socks_fallback = test_inbound(
            "socks-fallback",
            "127.0.0.1",
            18080,
            "socks",
            r#"{"auth":"password","accounts":[{"user":"synthetic-user","pass":"synthetic-password"}]}"#,
        );
        assert!(validate_shared_proxy_inbounds(
            &inbound_document(&[local_vless.clone(), socks_fallback]),
            InboundValidationPolicy::default(),
        )
        .is_err());

        let wildcard_http = test_inbound(
            "http-in",
            "0.0.0.0",
            18080,
            "http",
            r#"{"users":[{"user":"synthetic-user","pass":"synthetic-password"}]}"#,
        );
        assert!(validate_shared_proxy_inbounds(
            &inbound_document(&[local_vless.clone(), wildcard_http]),
            InboundValidationPolicy {
                allow_wildcard_listeners: true,
                allow_unauthenticated_loopback_tests: false,
            },
        )
        .is_err());

        let self_fallback = test_inbound(
            "vless-self",
            "127.0.0.1",
            18080,
            "vless",
            r#"{"clients":[{"id":"00000000-0000-4000-8000-000000000001"}],"decryption":"none","fallbacks":[{"dest":"127.0.0.1:18080"}]}"#,
        );
        assert!(validate_shared_proxy_inbounds(
            &inbound_document(&[self_fallback]),
            InboundValidationPolicy::default(),
        )
        .is_err());
    }

    #[test]
    fn mixed_inbound_rejects_udp_forwarding() {
        let mixed = test_inbound(
            "mixed-in",
            "127.0.0.1",
            21880,
            "mixed",
            r#"{"auth":"password","accounts":[{"user":"synthetic","pass":"synthetic"}],"udp":true}"#,
        );
        assert!(validate_shared_proxy_inbounds(
            &inbound_document(&[mixed]),
            InboundValidationPolicy::default(),
        )
        .unwrap_err()
        .to_string()
        .contains("UDP forwarding must be disabled"));
        let missing = test_inbound(
            "mixed-in",
            "127.0.0.1",
            21880,
            "mixed",
            r#"{"auth":"password","accounts":[{"user":"synthetic","pass":"synthetic"}]}"#,
        );
        assert!(validate_shared_proxy_inbounds(
            &inbound_document(&[missing]),
            InboundValidationPolicy::default(),
        )
        .is_err());
    }

    #[test]
    fn shared_generator_adds_and_validator_requires_private_destination_blocks() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let (template, output) = shared_fixture("mandatory-private-blocks");
        let worker = Worker {
            subsystem: Pool::Custom,
            id: "1".into(),
            socks_port: 19060,
        };
        configure_shared_workers(&template, &output, std::slice::from_ref(&worker)).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        assert!(generated.contains("\"domainStrategy\":\"AsIs\""));
        for range in private_destination_ranges() {
            assert!(generated.contains(range));
        }
        assert!(validate_shared_worker_config(&output, std::slice::from_ref(&worker)).is_ok());

        fs::write(&output, generated.replace("0.0.0.0/8", "0.0.0.0/32")).unwrap();
        let error =
            validate_shared_worker_config(&output, std::slice::from_ref(&worker)).unwrap_err();
        assert!(error
            .to_string()
            .contains("private, loopback, and link-local"));
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }
    #[test]
    fn updates_custom_pool_strategy_without_changing_other_balancers() {
        let p = std::env::temp_dir().join(format!("chetor-xray-{}.json", std::process::id()));
        fs::write(
            &p,
            r#"{"routing":{"balancers":[{"tag":"tor-pool","strategy":{"type":"leastPing"}},{"tag":"default-pool","strategy":{"type":"leastPing"}}]}}"#,
        )
        .unwrap();
        set_strategy(&p, "leastLoad").unwrap();
        let s = fs::read_to_string(&p).unwrap();
        assert!(s.contains(r#""tag":"tor-pool","strategy":{"type":"leastLoad"}"#));
        assert!(s.contains(r#""tag":"default-pool","strategy":{"type":"leastPing"}"#));
        let _ = fs::remove_file(p);
    }
    #[test]
    fn default_worker_config_routes_only_eligible_outbounds_and_fails_closed() {
        let p =
            std::env::temp_dir().join(format!("chetor-default-xray-{}.json", std::process::id()));
        fs::write(&p, r#"{"inbounds":[{"tag":"vless-tor"}],"outbounds":[{"tag":"tor-1","protocol":"socks"},{"tag":"blocked","protocol":"blackhole"}],"routing":{"balancers":[{"tag":"tor-pool","selector":["tor-"]}],"rules":[{"type":"field","inboundTag":["vless-tor"],"balancerTag":"tor-pool"}]}}"#).unwrap();
        configure_default_workers(&p, &[("direct".into(), 20000)]).unwrap();
        let one = fs::read_to_string(&p).unwrap();
        assert!(one.contains("tor-default-direct") && one.contains("20000"));
        assert!(one.contains("balancerTag") && one.contains("vless-tor"));
        configure_default_workers(&p, &[]).unwrap();
        let none = fs::read_to_string(&p).unwrap();
        assert!(none.contains("\"outboundTag\":\"blocked\""));
        assert!(!none.contains("tor-default-direct"));
        let _ = fs::remove_file(p);
    }
    #[test]
    fn minimal_acceptance_config_without_balancers_routes_directly_and_fails_closed() {
        let p =
            std::env::temp_dir().join(format!("chetor-xray-minimal-{}.json", std::process::id()));
        fs::write(
            &p,
            r#"{"log":{"loglevel":"warning"},"inbounds":[{"tag":"test","listen":"127.0.0.1","port":21080,"protocol":"socks"}],"outbounds":[{"tag":"tor-1","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19060}]}},{"tag":"tor-2","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19061}]}},{"tag":"tor-3","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19062}]}},{"tag":"tor-4","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19063}]}},{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[{"type":"field","inboundTag":["test"],"outboundTag":"tor-1"}]}}"#,
        )
        .unwrap();

        configure_default_workers(&p, &[]).unwrap();
        let closed = fs::read_to_string(&p).unwrap();
        assert!(closed.contains("\"outboundTag\":\"blocked\""));
        assert!(!closed.contains("balancerTag"));
        assert!(!closed.contains("tor-default-"));
        assert!(!closed.contains("19060"));

        configure_default_workers(&p, &[("snowflake".into(), 20002)]).unwrap();
        let routed = fs::read_to_string(&p).unwrap();
        assert!(routed.contains("tor-default-snowflake"));
        assert!(routed.contains("\"port\":20002"));
        assert!(routed.contains("\"outboundTag\":\"tor-default-snowflake\""));
        assert!(!routed.contains("balancerTag"));
        assert!(!routed.contains("19060"));

        fs::write(&p, r#"{"outbounds":[],"routing":{}}"#).unwrap();
        let error = configure_default_workers(&p, &[]).unwrap_err();
        assert!(error.to_string().contains("routing.rules"));
        let _ = fs::remove_file(p);
    }
    #[test]
    fn adds_private_loopback_api_and_is_idempotent() {
        let p = std::env::temp_dir().join(format!("chetor-xray-api-{}.json", std::process::id()));
        fs::write(&p,r#"{"log":{"loglevel":"warning"},"inbounds":[{"listen":"127.0.0.1","port":21080,"protocol":"socks","settings":{"auth":"noauth"}}],"outbounds":[{"tag":"tor-1","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19060}]}}],"routing":{"rules":[]}}"#).unwrap();
        enable_local_api(&p).unwrap();
        enable_local_api(&p).unwrap();
        let t = fs::read_to_string(&p).unwrap();
        assert_eq!(t.matches("chetor-api").count(), 4);
        assert!(t.contains("127.0.0.1"));
        if std::path::Path::new("vendor/xray").exists() {
            let result = Command::new("vendor/xray")
                .args(["run", "-test", "-config"])
                .arg(&p)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(result.success());
        }
        let _ = fs::remove_file(p);
    }
    fn custom_template() -> &'static str {
        r#"{"log":{"loglevel":"warning"},"inbounds":[{"tag":"custom-in","listen":"127.0.0.1","port":21080,"protocol":"vless","settings":{"clients":[{"id":"00000000-0000-4000-8000-000000000001"}],"decryption":"none"},"streamSettings":{"security":"tls","tlsSettings":{"certificates":[{"certificate":"fixture-cert","key":"fixture-key"}]}}},{"tag":"default-in","listen":"127.0.0.1","port":21081,"protocol":"socks","settings":{"auth":"password","users":[{"user":"synthetic","pass":"synthetic-password"}]}}],"outbounds":[{"tag":"tor-1","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19060}]}},{"tag":"tor-4","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19063}]}},{"tag":"tor-default-snowflake","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":20002}]}},{"tag":"blocked","protocol":"blackhole"},{"tag":"freedom","protocol":"freedom"}],"routing":{"balancers":[{"tag":"tor-pool","selector":["tor-1","tor-4"],"strategy":{"type":"leastPing"}},{"tag":"default-pool","selector":["tor-default-"]}],"rules":[{"type":"field","inboundTag":["custom-in"],"balancerTag":"tor-pool"},{"type":"field","inboundTag":["default-in"],"balancerTag":"default-pool"},{"type":"field","outboundTag":"freedom"}]}}"#
    }

    fn custom_worker_fixture(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("chetor-custom-xray-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.json");
        let output = dir.join("runtime/custom/xray.json");
        fs::write(&template, custom_template()).unwrap();
        (template, output)
    }

    #[test]
    fn custom_config_generates_minimal_original_and_maximum_pools() {
        for (name, serving, workers) in [
            ("minimal", 1, vec![(1, 19060)]),
            (
                "original",
                4,
                vec![(1, 19060), (2, 19061), (3, 19062), (4, 19063)],
            ),
            (
                "maximum",
                10,
                (1..=10).map(|id| (id, 19059 + id as u16)).collect(),
            ),
        ] {
            let (template, output) = custom_worker_fixture(name);
            let original = fs::read_to_string(&template).unwrap();
            configure_custom_workers(&template, &output, serving, &workers).unwrap();
            let generated = fs::read_to_string(&output).unwrap();
            assert_eq!(fs::read_to_string(&template).unwrap(), original);
            assert!(generated.contains("\"port\":21080"));
            assert!(generated.contains("\"decryption\":\"none\""));
            assert!(generated.contains("\"security\":\"tls\""));
            assert!(generated.contains("fixture-cert") && generated.contains("fixture-key"));
            assert!(generated.contains("tor-default-snowflake"));
            assert!(generated.contains("default-pool"));
            assert!(generated.contains("\"balancerTag\":\"default-pool\""));
            for (id, port) in &workers {
                assert!(generated.contains(&format!("\"tag\":\"tor-{id}\"")));
                assert!(generated.contains(&format!("\"port\":{port}")));
            }
            assert!(!generated.contains("\"tag\":\"tor-11\""));
            assert!(validate_custom_worker_config(&output, &workers).is_ok());
            let _ = fs::remove_dir_all(template.parent().unwrap());
        }
    }

    #[test]
    fn custom_config_excludes_testers_and_blocks_empty_pool_without_direct_fallback() {
        let (template, output) = custom_worker_fixture("empty");
        let source = fs::read_to_string(&template).unwrap();
        assert!(configure_custom_workers(&template, &output, 4, &[(5, 19064)]).is_err());
        configure_custom_workers(&template, &output, 4, &[]).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        assert!(generated.contains("\"outboundTag\":\"blocked\""));
        assert!(!generated.contains("\"balancerTag\":\"tor-pool\""));
        assert!(!generated.contains("\"tag\":\"tor-pool\""));
        assert!(!generated.contains("\"tag\":\"tor-1\""));
        assert!(generated.contains("\"tag\":\"freedom\""));
        assert!(generated.contains("\"tag\":\"tor-default-snowflake\""));
        assert_eq!(fs::read_to_string(&template).unwrap(), source);
        assert!(validate_custom_worker_config(&output, &[]).is_ok());
        fs::write(
            &template,
            source.replace("\"protocol\":\"blackhole\"", "\"protocol\":\"freedom\""),
        )
        .unwrap();
        assert!(configure_custom_workers(&template, &output, 4, &[]).is_err());
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }

    #[test]
    fn custom_config_adds_balancer_when_template_has_only_direct_worker_route() {
        let dir = std::env::temp_dir().join(format!(
            "chetor-custom-xray-no-balancer-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.json");
        let output = dir.join("runtime.json");
        fs::write(
            &template,
            r#"{"inbounds":[{"tag":"custom-in","listen":"127.0.0.1","port":21080,"protocol":"http","settings":{"users":[{"user":"synthetic","pass":"synthetic-password"}]}}],"outbounds":[{"tag":"tor-1","protocol":"socks"},{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[{"inboundTag":["custom-in"],"outboundTag":"tor-1"}]}}"#,
        )
        .unwrap();
        configure_custom_workers(&template, &output, 1, &[(1, 19060)]).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        assert!(generated.contains("\"tag\":\"tor-pool\""));
        assert!(generated.contains("\"selector\":[\"tor-1\"]"));
        assert!(generated.contains("\"balancerTag\":\"tor-pool\""));
        assert!(validate_custom_worker_config(&output, &[(1, 19060)]).is_ok());
        let _ = fs::remove_dir_all(dir);
    }

    fn shared_fixture(label: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("chetor-shared-xray-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.json");
        let output = dir.join("runtime/xray.json");
        fs::write(&template, custom_template()).unwrap();
        (template, output)
    }

    #[test]
    fn shared_generator_routes_mixed_pool_and_preserves_template_security() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let (template, output) = shared_fixture("mixed");
        let original = fs::read_to_string(&template).unwrap();
        let workers = vec![
            Worker {
                subsystem: Pool::Custom,
                id: "1".into(),
                socks_port: 19060,
            },
            Worker {
                subsystem: Pool::Default,
                id: "snowflake".into(),
                socks_port: 20002,
            },
        ];
        configure_shared_workers(&template, &output, &workers).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        assert_eq!(fs::read_to_string(&template).unwrap(), original);
        assert!(generated.contains("00000000-0000-4000-8000-000000000001"));
        assert!(generated.contains("fixture-cert") && generated.contains("fixture-key"));
        assert!(generated.contains("\"tag\":\"tor-shared-default-snowflake\""));
        assert!(generated.contains("\"tag\":\"tor-shared-custom-1\""));
        assert!(!generated.contains("\"tag\":\"tor-default-snowflake\""));
        assert!(!generated.contains("\"tag\":\"tor-1\""));
        assert!(generated.contains("\"tag\":\"tor-shared-pool\""));
        assert!(generated.contains("\"address\":\"127.0.0.1\",\"port\":22005"));
        assert!(generated.contains("\"address\":\"127.0.0.1\",\"port\":22002"));
        assert!(!generated.contains("\"address\":\"127.0.0.1\",\"port\":19060"));
        assert!(generated
            .contains("\"selector\":[\"tor-shared-default-snowflake\",\"tor-shared-custom-1\"]"));
        assert!(generated.contains("\"domainStrategy\":\"AsIs\""));
        assert_eq!(
            generated
                .matches("\"balancerTag\":\"tor-shared-pool\"")
                .count(),
            2
        );
        assert!(validate_shared_worker_config(&output, &workers).is_ok());
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }

    #[test]
    fn shared_generator_rejects_template_dns_section() {
        let (template, output) = shared_fixture("reject-dns");
        let original = fs::read_to_string(&template).unwrap();
        fs::write(
            &template,
            original.replacen('{', r#"{"dns":{"servers":["1.1.1.1"]},"#, 1),
        )
        .unwrap();
        let error = configure_shared_workers(&template, &output, &[]).unwrap_err();
        assert!(error.to_string().contains("must not define DNS"));
        assert!(!output.exists());
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }

    #[test]
    fn stale_adapter_route_fails_closed_until_worker_reconciliation() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let (template, output) = shared_fixture("stale-adapter");
        let workers = [
            Worker {
                subsystem: Pool::Custom,
                id: "1".into(),
                socks_port: 19060,
            },
            Worker {
                subsystem: Pool::Default,
                id: "snowflake".into(),
                socks_port: 20002,
            },
        ];
        // No adapter listeners exist here: stale routes still target adapter-only ports.
        configure_shared_workers(&template, &output, &workers).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        assert!(generated.contains("\"port\":22005"));
        assert!(generated.contains("\"port\":22002"));
        assert!(!generated.contains("\"port\":19060"));
        assert!(!generated.contains("\"port\":20002"));
        assert!(generated.contains("\"fallbackTag\":\"blocked\""));
        assert!(validate_shared_worker_config(&output, &workers).is_ok());
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }

    #[test]
    fn shared_generator_supports_single_worker_and_empty_fail_closed_pool() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let (template, output) = shared_fixture("single-empty");
        let single = vec![Worker {
            subsystem: Pool::Default,
            id: "direct".into(),
            socks_port: 20000,
        }];
        configure_shared_workers(&template, &output, &single).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        assert!(generated.contains("\"outboundTag\":\"tor-shared-default-direct\""));
        assert!(!generated.contains("tor-shared-pool"));
        assert!(validate_shared_worker_config(&output, &single).is_ok());

        configure_shared_workers(&template, &output, &[]).unwrap();
        let blocked = fs::read_to_string(&output).unwrap();
        assert_eq!(blocked.matches("\"outboundTag\":\"blocked\"").count(), 3);
        assert!(blocked.contains("\"ip\":[\"0.0.0.0/8\""));
        assert!(!blocked.contains("tor-shared-default-direct"));
        assert!(!blocked.contains("tor-shared-pool"));
        assert!(blocked.contains("\"protocol\":\"blackhole\""));
        assert!(validate_shared_worker_config(&output, &[]).is_ok());
        let routing = blocked.split("\"routing\":").nth(1).unwrap();
        assert!(
            routing.find("\"outboundTag\":\"blocked\"").unwrap()
                < routing.find("\"outboundTag\":\"freedom\"").unwrap()
        );
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }

    #[test]
    fn shared_generator_uses_blackhole_for_default_and_least_ping_fallback() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let (template, output) = shared_fixture("blackhole-fallback");
        let original = fs::read_to_string(&template).unwrap();
        let freedom_first = original.replace(
            r#"{"tag":"blocked","protocol":"blackhole"},{"tag":"freedom","protocol":"freedom"}"#,
            r#"{"tag":"freedom","protocol":"freedom"},{"tag":"blocked","protocol":"blackhole"}"#,
        );
        assert_ne!(original, freedom_first);
        fs::write(&template, freedom_first).unwrap();
        let workers = [
            Worker {
                subsystem: Pool::Custom,
                id: "1".into(),
                socks_port: 19060,
            },
            Worker {
                subsystem: Pool::Default,
                id: "snowflake".into(),
                socks_port: 20002,
            },
        ];
        configure_shared_workers(&template, &output, &workers).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        assert!(generated.contains(r#""outbounds":[{"tag":"blocked","protocol":"blackhole"}"#));
        assert!(generated.contains(r#""fallbackTag":"blocked""#));
        assert!(generated.contains(r#""targetStrategy":"AsIs""#));
        assert!(validate_shared_worker_config(&output, &workers).is_ok());

        fs::write(
            &output,
            generated.replace(r#""targetStrategy":"AsIs""#, r#""targetStrategy":"UseIP""#),
        )
        .unwrap();
        let error = validate_shared_worker_config(&output, &workers).unwrap_err();
        assert!(error.to_string().contains("remote hostname resolution"));

        fs::write(
            &output,
            generated.replace(",\"fallbackTag\":\"blocked\"", ""),
        )
        .unwrap();
        let error = validate_shared_worker_config(&output, &workers).unwrap_err();
        assert!(error.to_string().contains("blocked fallback"));
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }

    #[test]
    fn shared_generator_rejects_invalid_pool_and_bad_blackhole_configuration() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let (template, output) = shared_fixture("invalid");
        let invalid_port = Worker {
            subsystem: Pool::Default,
            id: "direct".into(),
            socks_port: 19060,
        };
        assert!(configure_shared_workers(&template, &output, &[invalid_port]).is_err());
        let source = fs::read_to_string(&template).unwrap();
        fs::write(
            &template,
            source.replace("\"protocol\":\"blackhole\"", "\"protocol\":\"freedom\""),
        )
        .unwrap();
        assert!(configure_shared_workers(&template, &output, &[]).is_err());
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }

    #[test]
    fn shared_generator_preserves_private_blackhole_rules_before_worker_routes() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let dir = std::env::temp_dir().join(format!(
            "chetor-shared-private-block-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.json");
        let output = dir.join("runtime.json");
        fs::write(
            &template,
            r#"{"inbounds":[{"tag":"proxy-in","listen":"127.0.0.1","port":21080,"protocol":"socks","settings":{"auth":"password","users":[{"user":"synthetic","pass":"synthetic-password"}]}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"},{"tag":"freedom","protocol":"freedom"}],"routing":{"rules":[{"type":"field","inboundTag":["proxy-in"],"ip":["geoip:private"],"outboundTag":"blocked"},{"type":"field","outboundTag":"freedom"}]}}"#,
        )
        .unwrap();
        let worker = Worker {
            subsystem: Pool::Custom,
            id: "1".into(),
            socks_port: 19060,
        };
        configure_shared_workers(&template, &output, std::slice::from_ref(&worker)).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        let rules = generated.split("\"rules\":").nth(1).unwrap();
        let blocked = rules.find("geoip:private").unwrap();
        let worker_route = rules.find("tor-shared-custom-1").unwrap();
        let direct_fallback = rules.find("freedom").unwrap();
        assert!(blocked < worker_route && worker_route < direct_fallback);
        assert!(validate_shared_worker_config(&output, std::slice::from_ref(&worker)).is_ok());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn shared_generator_preserves_private_blackhole_balancer_rules() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let dir = std::env::temp_dir().join(format!(
            "chetor-shared-private-balancer-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.json");
        let output = dir.join("runtime.json");
        fs::write(
            &template,
            r#"{"inbounds":[{"tag":"proxy-in","listen":"127.0.0.1","port":21080,"protocol":"socks","settings":{"auth":"password","users":[{"user":"synthetic","pass":"synthetic-password"}]}}],"outbounds":[{"tag":"blocked","protocol":"blackhole"},{"tag":"freedom","protocol":"freedom"}],"routing":{"balancers":[{"tag":"private-deny","selector":["blocked"]}],"rules":[{"type":"field","inboundTag":["proxy-in"],"ip":["geoip:private"],"balancerTag":"private-deny"},{"type":"field","outboundTag":"freedom"}]}}"#,
        )
        .unwrap();
        let worker = Worker {
            subsystem: Pool::Custom,
            id: "1".into(),
            socks_port: 19060,
        };
        configure_shared_workers(&template, &output, std::slice::from_ref(&worker)).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        let rules = generated.split("\"rules\":").nth(1).unwrap();
        assert!(rules.find("geoip:private").unwrap() < rules.find("tor-shared-custom-1").unwrap());
        assert!(validate_shared_worker_config(&output, std::slice::from_ref(&worker)).is_ok());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn shared_validator_rejects_direct_route_for_client_inbound() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let (template, output) = shared_fixture("direct-route-rejected");
        let worker = Worker {
            subsystem: Pool::Default,
            id: "direct".into(),
            socks_port: 20000,
        };
        configure_shared_workers(&template, &output, std::slice::from_ref(&worker)).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        fs::write(
            &output,
            generated.replace(
                "\"outboundTag\":\"tor-shared-default-direct\"",
                "\"outboundTag\":\"freedom\"",
            ),
        )
        .unwrap();
        assert!(validate_shared_worker_config(&output, &[worker]).is_err());
        let _ = fs::remove_dir_all(template.parent().unwrap());
    }

    #[test]
    fn shared_routes_precede_direct_fallback_rules() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let dir = std::env::temp_dir().join(format!("chetor-shared-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.json");
        let output = dir.join("runtime.json");
        fs::write(
            &template,
            r#"{"inbounds":[{"tag":"proxy-in","listen":"127.0.0.1","port":21080,"protocol":"socks","settings":{"auth":"password","users":[{"user":"synthetic","pass":"synthetic-password"}]}}],"outbounds":[{"tag":"freedom","protocol":"freedom"},{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[{"type":"field","outboundTag":"freedom"},{"type":"field","inboundTag":["proxy-in"],"outboundTag":"freedom"}]}}"#,
        )
        .unwrap();
        let worker = Worker {
            subsystem: Pool::Custom,
            id: "1".into(),
            socks_port: 19060,
        };
        configure_shared_workers(&template, &output, &[worker]).unwrap();
        let generated = fs::read_to_string(&output).unwrap();
        let routing = generated.split("\"routing\":").nth(1).unwrap();
        assert!(routing.find("inboundTag").unwrap() < routing.find("outboundTag").unwrap());
        assert!(routing.contains("\"outboundTag\":\"tor-shared-custom-1\""));
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn augmented_mounted_xray_config_passes_bundled_validator_when_available() {
        let source = Path::new("config/xray.json");
        if !source.exists()
            || !Path::new("vendor/xray").exists()
            || !Path::new("/run/chetor-secrets/tls.crt").is_file()
            || !Path::new("/run/chetor-secrets/tls.key").is_file()
        {
            return;
        }
        let p =
            std::env::temp_dir().join(format!("chetor-xray-mounted-{}.json", std::process::id()));
        fs::copy(source, &p).unwrap();
        validate_custom_worker_config(&p, &[(1, 19060), (2, 19061), (3, 19062), (4, 19063)])
            .unwrap();
        enable_local_api(&p).unwrap();
        let result = Command::new("vendor/xray")
            .args(["run", "-test", "-config"])
            .arg(&p)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(result.success());
        let _ = fs::remove_file(p);
    }
}
