use crate::serving::EligibleServingWorker;
use std::{
    fs, io,
    path::Path,
    process::{Command, Stdio},
};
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
pub fn configure_shared_workers(
    template: &Path,
    output: &Path,
    workers: &[EligibleServingWorker],
) -> io::Result<()> {
    let mut workers = workers.to_vec();
    workers.sort();
    let mut tags = std::collections::HashSet::new();
    for worker in &workers {
        let port_valid = match worker.subsystem {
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
        if !port_valid || !tags.insert(worker.outbound_tag()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid or duplicate shared serving worker",
            ));
        }
    }

    let mut text = fs::read_to_string(template)?;
    let outbounds = property_array(&text, "outbounds", "outbounds")?;
    let outbounds_end = matching(&text, outbounds, '[', ']')?;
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
    for worker in &workers {
        outbound_objects.push(format!(
            "{{\"tag\":\"{}\",\"protocol\":\"socks\",\"settings\":{{\"servers\":[{{\"address\":\"127.0.0.1\",\"port\":{}}}]}}}}",
            worker.outbound_tag(),
            worker.socks_port
        ));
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

    let inbounds = property_array(&text, "inbounds", "inbounds")?;
    let inbounds_end = matching(&text, inbounds, '[', ']')?;
    let inbound_objects = array_objects(&text[inbounds + 1..inbounds_end])?;
    let proxy_tags = inbound_objects
        .iter()
        .filter_map(|object| string_property(object, "tag"))
        .filter(|tag| *tag != "chetor-api")
        .map(str::to_string)
        .collect::<std::collections::BTreeSet<_>>();
    if proxy_tags.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "shared Xray config has no tagged proxy inbounds",
        ));
    }

    let rules_start = property_array(&routing_object, "rules", "routing.rules")?;
    let rules_end = matching(&routing_object, rules_start, '[', ']')?;
    let rules = array_objects(&routing_object[rules_start + 1..rules_end])?;
    let mut routed = std::collections::BTreeSet::new();
    let mut proxy_rules = Vec::new();
    let mut remaining_rules = Vec::new();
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
        let targets_worker = string_property(&rule, "balancerTag")
            .is_some_and(|tag| worker_balancers.contains(tag) || tag == "tor-shared-pool")
            || string_property(&rule, "outboundTag").is_some_and(|tag| tag.starts_with("tor-"));
        if matched.is_empty() && !targets_worker {
            remaining_rules.push(rule);
            continue;
        }
        routed.extend(matched);
        set_route_target(&mut rule, use_balancer, &target);
        if tags.iter().any(|tag| proxy_tags.contains(tag)) {
            proxy_rules.push(rule);
        } else {
            remaining_rules.push(rule);
        }
    }
    let mut additions = proxy_tags
        .difference(&routed)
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
    proxy_rules.append(&mut additions);
    proxy_rules.append(&mut remaining_rules);
    routing_object.replace_range(
        rules_start..=rules_end,
        &format!("[{}]", proxy_rules.join(",")),
    );

    if workers.len() > 1 {
        let selectors = workers
            .iter()
            .map(|worker| format!("\"{}\"", worker.outbound_tag()))
            .collect::<Vec<_>>()
            .join(",");
        balancers.push(format!(
            "{{\"tag\":\"tor-shared-pool\",\"selector\":[{selectors}],\"strategy\":{{\"type\":\"leastPing\"}}}}"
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
    validate_shared_worker_config(&tmp, &workers)?;
    fs::rename(tmp, output)?;
    Ok(())
}

pub fn validate_shared_worker_config(
    path: &Path,
    workers: &[EligibleServingWorker],
) -> io::Result<()> {
    let text = fs::read_to_string(path)?;
    let outbounds = property_array(&text, "outbounds", "outbounds")?;
    let end = matching(&text, outbounds, '[', ']')?;
    let objects = array_objects(&text[outbounds + 1..end])?;
    if !objects.iter().any(|object| {
        string_property(object, "tag") == Some("blocked")
            && string_property(object, "protocol") == Some("blackhole")
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "shared Xray config missing fail-closed blackhole outbound",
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
        if !has_port_value(outbound, worker.socks_port) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "shared worker outbound port mismatch",
            ));
        }
    }
    let routing = property_object(&text, "routing", "routing")?;
    let routing_end = matching(&text, routing, '{', '}')?;
    let routing = &text[routing..=routing_end];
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
    let inbound_start = property_array(&text, "inbounds", "inbounds")?;
    let inbound_end = matching(&text, inbound_start, '[', ']')?;
    let inbound_objects = array_objects(&text[inbound_start + 1..inbound_end])?;
    let proxy_tags = inbound_objects
        .iter()
        .filter_map(|object| string_property(object, "tag"))
        .filter(|tag| *tag != "chetor-api")
        .collect::<Vec<_>>();
    for inbound in proxy_tags {
        let matching_rule = rules.iter().any(|rule| {
            string_array_property(rule, "inboundTag")
                .is_ok_and(|tags| tags.iter().any(|tag| tag == inbound))
                && if tags.len() > 1 {
                    string_property(rule, "balancerTag") == Some(expected_target.as_str())
                } else {
                    string_property(rule, "outboundTag") == Some(expected_target.as_str())
                }
        });
        if !matching_rule {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("proxy inbound '{inbound}' lacks shared worker or blocked route"),
            ));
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
        r#"{"log":{"loglevel":"warning"},"inbounds":[{"tag":"custom-in","listen":"127.0.0.1","port":21080,"protocol":"vless","settings":{"clients":[{"id":"fixture-id"}],"decryption":"none"},"streamSettings":{"security":"tls","tlsSettings":{"certificates":[{"certificate":"fixture-cert","key":"fixture-key"}]}}},{"tag":"default-in"}],"outbounds":[{"tag":"tor-1","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19060}]}},{"tag":"tor-4","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":19063}]}},{"tag":"tor-default-snowflake","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":20002}]}},{"tag":"blocked","protocol":"blackhole"},{"tag":"freedom","protocol":"freedom"}],"routing":{"balancers":[{"tag":"tor-pool","selector":["tor-1","tor-4"],"strategy":{"type":"leastPing"}},{"tag":"default-pool","selector":["tor-default-"]}],"rules":[{"type":"field","inboundTag":["custom-in"],"balancerTag":"tor-pool"},{"type":"field","inboundTag":["default-in"],"balancerTag":"default-pool"}]}}"#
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
            r#"{"inbounds":[{"tag":"custom-in"}],"outbounds":[{"tag":"tor-1","protocol":"socks"},{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[{"inboundTag":["custom-in"],"outboundTag":"tor-1"}]}}"#,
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
        assert!(generated.contains("fixture-id"));
        assert!(generated.contains("fixture-cert") && generated.contains("fixture-key"));
        assert!(generated.contains("\"tag\":\"tor-shared-default-snowflake\""));
        assert!(generated.contains("\"tag\":\"tor-shared-custom-1\""));
        assert!(!generated.contains("\"tag\":\"tor-default-snowflake\""));
        assert!(!generated.contains("\"tag\":\"tor-1\""));
        assert!(generated.contains("\"tag\":\"tor-shared-pool\""));
        assert!(generated
            .contains("\"selector\":[\"tor-shared-default-snowflake\",\"tor-shared-custom-1\"]"));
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
        assert_eq!(blocked.matches("\"outboundTag\":\"blocked\"").count(), 2);
        assert!(!blocked.contains("tor-shared-default-direct"));
        assert!(!blocked.contains("tor-shared-pool"));
        assert!(blocked.contains("\"protocol\":\"blackhole\""));
        assert!(validate_shared_worker_config(&output, &[]).is_ok());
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
    fn shared_routes_precede_direct_fallback_rules() {
        use crate::serving::{EligibleServingWorker as Worker, WorkerSubsystem as Pool};
        let dir = std::env::temp_dir().join(format!("chetor-shared-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.json");
        let output = dir.join("runtime.json");
        fs::write(
            &template,
            r#"{"inbounds":[{"tag":"proxy-in"}],"outbounds":[{"tag":"freedom","protocol":"freedom"},{"tag":"blocked","protocol":"blackhole"}],"routing":{"rules":[{"type":"field","outboundTag":"freedom"},{"type":"field","inboundTag":["proxy-in"],"outboundTag":"freedom"}]}}"#,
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
