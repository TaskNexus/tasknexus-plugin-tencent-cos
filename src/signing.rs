use std::collections::{BTreeMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use md5::{Digest as Md5Digest, Md5};
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::Sha256;

type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;

pub const MAX_TEXT_EDIT_BYTES: usize = 5 * 1024 * 1024;
pub const MULTIPART_THRESHOLD_BYTES: usize = 10 * 1024 * 1024;
pub const MULTIPART_PART_SIZE_BYTES: usize = 8 * 1024 * 1024;

pub fn mask_secret_id(secret_id: &str) -> String {
    let trimmed = secret_id.trim();
    if trimmed.chars().count() <= 8 {
        return "*".repeat(trimmed.chars().count());
    }
    let prefix: String = trimmed.chars().take(6).collect();
    let suffix: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}****{suffix}")
}

pub fn ensure_https_prefix(domain: &str) -> String {
    let cleaned = domain.trim().trim_end_matches('/');
    if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
        cleaned.to_string()
    } else {
        format!("https://{cleaned}")
    }
}

pub fn percent_encode(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            output.push(*byte as char);
        } else {
            output.push_str(&format!("%{:02X}", byte));
        }
    }
    output
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = hex_nibble(bytes[index + 1]);
            let low = hex_nibble(bytes[index + 2]);
            if let (Some(high_bits), Some(low_bits)) = (high, low) {
                decoded.push((high_bits << 4) | low_bits);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn encode_cos_key(object_key: &str) -> String {
    let trailing_slash = object_key.ends_with('/') && object_key.len() > 1;
    let encoded = object_key
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(percent_encode)
        .collect::<Vec<_>>()
        .join("/");
    if trailing_slash && !encoded.is_empty() {
        format!("{encoded}/")
    } else {
        encoded
    }
}

pub fn normalize_relative_path(raw_path: &str, allow_root: bool) -> Result<String, String> {
    if raw_path.contains('\0') {
        return Err("对象路径包含非法段（不允许包含 .. 或空字节）。".to_string());
    }
    let replaced = raw_path.trim().replace('\\', "/");
    let mut segments = Vec::new();
    for segment in replaced.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err("对象路径包含非法段（不允许包含 .. 或空字节）。".to_string());
        }
        segments.push(segment);
    }
    let normalized = segments.join("/");
    if normalized.is_empty() && !allow_root {
        return Err("对象路径不能为空。".to_string());
    }
    Ok(normalized)
}

pub fn join_relative_path(parent_path: &str, child_name: &str) -> Result<String, String> {
    let clean_parent = normalize_relative_path(parent_path, true)?;
    let clean_child = normalize_relative_path(child_name, false)?;
    if clean_parent.is_empty() {
        Ok(clean_child)
    } else {
        Ok(format!("{clean_parent}/{clean_child}"))
    }
}

pub fn guess_content_type(file_name: &str) -> &'static str {
    let lowered = file_name.trim().to_ascii_lowercase();
    if lowered.ends_with(".apk") {
        "application/vnd.android.package-archive"
    } else if lowered.ends_with(".ipa") {
        "application/octet-stream"
    } else if lowered.ends_with(".plist") || lowered.ends_with(".xml") {
        "application/xml; charset=utf-8"
    } else if lowered.ends_with(".json") || lowered.ends_with(".manifest") {
        "application/json; charset=utf-8"
    } else if lowered.ends_with(".yaml")
        || lowered.ends_with(".yml")
        || lowered.ends_with(".txt")
        || lowered.ends_with(".md")
        || lowered.ends_with(".log")
        || lowered.ends_with(".ini")
        || lowered.ends_with(".toml")
        || lowered.ends_with(".sh")
    {
        "text/plain; charset=utf-8"
    } else if lowered.ends_with(".html") || lowered.ends_with(".htm") {
        "text/html; charset=utf-8"
    } else if lowered.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lowered.ends_with(".js") || lowered.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if lowered.ends_with(".csv") {
        "text/csv; charset=utf-8"
    } else if lowered.ends_with(".svg") {
        "image/svg+xml"
    } else if lowered.ends_with(".png") {
        "image/png"
    } else if lowered.ends_with(".jpg") || lowered.ends_with(".jpeg") {
        "image/jpeg"
    } else if lowered.ends_with(".gif") {
        "image/gif"
    } else if lowered.ends_with(".webp") {
        "image/webp"
    } else if lowered.ends_with(".pdf") {
        "application/pdf"
    } else if lowered.ends_with(".zip") {
        "application/zip"
    } else if lowered.ends_with(".gz") {
        "application/gzip"
    } else if lowered.ends_with(".wasm") {
        "application/wasm"
    } else {
        "application/octet-stream"
    }
}

pub fn build_cos_host(bucket_name: &str, region: &str, endpoint_mode: &str) -> String {
    match endpoint_mode {
        "accelerate" => format!("{bucket_name}.cos.accelerate.myqcloud.com"),
        "internal" => format!("{bucket_name}.cos-internal.{region}.tencentcos.cn"),
        _ => format!("{bucket_name}.cos.{region}.myqcloud.com"),
    }
}

pub fn build_cos_object_url(
    bucket: &str,
    region: &str,
    object_key: &str,
) -> Result<String, String> {
    let clean_bucket = bucket.trim();
    let clean_region = region.trim();
    let clean_key = normalize_relative_path(object_key, false)?;
    if clean_bucket.is_empty() {
        return Err("COS 存储桶名称不能为空".to_string());
    }
    if clean_region.is_empty() {
        return Err("COS 地域标识不能为空".to_string());
    }
    let encoded = encode_cos_key(&clean_key);
    Ok(format!(
        "https://{clean_bucket}.cos.{clean_region}.myqcloud.com/{encoded}"
    ))
}

pub fn sign_request_digest(
    secret_key: &str,
    key_time: &str,
    canonical_request: &str,
) -> Result<String, String> {
    if secret_key.is_empty() {
        return Err("COS 签名密钥不能为空".to_string());
    }
    if key_time.trim().is_empty() {
        return Err("签名有效时间窗口不能为空".to_string());
    }
    let mut key_mac = HmacSha256::new_from_slice(secret_key.as_bytes())
        .map_err(|error| format!("初始化签名密钥失败：{error}"))?;
    key_mac.update(key_time.as_bytes());
    let sign_key = hex::encode(key_mac.finalize().into_bytes());

    let mut request_mac = HmacSha256::new_from_slice(sign_key.as_bytes())
        .map_err(|error| format!("初始化请求签名失败：{error}"))?;
    request_mac.update(canonical_request.as_bytes());
    Ok(hex::encode(request_mac.finalize().into_bytes()))
}

pub fn build_cos_v5_authorization_at(
    secret_id: &str,
    secret_key: &str,
    method: &str,
    uri_pathname: &str,
    query_params: &BTreeMap<String, String>,
    signed_headers: &BTreeMap<String, String>,
    start_timestamp: i64,
    expires_seconds: i64,
) -> Result<(String, String, String, String, String), String> {
    if secret_key.is_empty() {
        return Err("COS 签名密钥不能为空".to_string());
    }
    let end_timestamp = start_timestamp + expires_seconds.clamp(60, 2_592_000);
    let key_time = format!("{start_timestamp};{end_timestamp}");

    let mut sign_key_mac = HmacSha1::new_from_slice(secret_key.as_bytes())
        .map_err(|error| format!("初始化 COS 签名密钥失败：{error}"))?;
    sign_key_mac.update(key_time.as_bytes());
    let sign_key = hex::encode(sign_key_mac.finalize().into_bytes());

    let mut encoded_params = BTreeMap::new();
    for (param_key, param_value) in query_params {
        encoded_params.insert(
            percent_encode(&param_key.to_ascii_lowercase()),
            percent_encode(param_value),
        );
    }
    let url_param_list = encoded_params
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(";");
    let http_parameters = encoded_params
        .iter()
        .map(|(param_key, param_value)| format!("{param_key}={param_value}"))
        .collect::<Vec<_>>()
        .join("&");

    let mut encoded_headers = BTreeMap::new();
    for (header_key, header_value) in signed_headers {
        encoded_headers.insert(
            percent_encode(&header_key.to_ascii_lowercase()),
            percent_encode(header_value.trim()),
        );
    }
    let header_list = encoded_headers
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(";");
    let http_headers = encoded_headers
        .iter()
        .map(|(header_key, header_value)| format!("{header_key}={header_value}"))
        .collect::<Vec<_>>()
        .join("&");

    let http_string = format!(
        "{}\n{}\n{}\n{}\n",
        method.to_ascii_lowercase(),
        uri_pathname,
        http_parameters,
        http_headers
    );
    let mut sha1_hasher = Sha1::new();
    sha1_hasher.update(http_string.as_bytes());
    let http_string_sha1 = hex::encode(sha1_hasher.finalize());
    let string_to_sign = format!("sha1\n{key_time}\n{http_string_sha1}\n");

    let mut signature_mac = HmacSha1::new_from_slice(sign_key.as_bytes())
        .map_err(|error| format!("计算 COS 请求签名失败：{error}"))?;
    signature_mac.update(string_to_sign.as_bytes());
    let signature = hex::encode(signature_mac.finalize().into_bytes());

    let authorization = format!(
        "q-sign-algorithm=sha1&q-ak={secret_id}&q-sign-time={key_time}&q-key-time={key_time}&q-header-list={header_list}&q-url-param-list={url_param_list}&q-signature={signature}"
    );
    Ok((authorization, key_time, header_list, url_param_list, signature))
}

pub fn build_cos_v5_authorization(
    secret_id: &str,
    secret_key: &str,
    method: &str,
    uri_pathname: &str,
    query_params: &BTreeMap<String, String>,
    signed_headers: &BTreeMap<String, String>,
    expires_seconds: i64,
) -> Result<(String, String, String, String, String), String> {
    build_cos_v5_authorization_at(
        secret_id,
        secret_key,
        method,
        uri_pathname,
        query_params,
        signed_headers,
        Utc::now().timestamp(),
        expires_seconds,
    )
}

pub fn compute_content_md5_base64(payload: &[u8]) -> String {
    let mut hasher = Md5::new();
    hasher.update(payload);
    BASE64_STANDARD.encode(hasher.finalize())
}

pub fn escape_xml(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for character in input.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

pub fn unescape_xml(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub fn extract_xml_blocks(xml: &str, tag: &str) -> Vec<String> {
    let open_prefix = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut results = Vec::new();
    let mut remaining = xml;
    while let Some(start_index) = remaining.find(&open_prefix) {
        let after_prefix = &remaining[start_index + open_prefix.len()..];
        let Some(first_byte) = after_prefix.as_bytes().first() else {
            break;
        };
        if !matches!(first_byte, b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/') {
            remaining = after_prefix;
            continue;
        }
        let Some(tag_end_offset) = after_prefix.find('>') else {
            break;
        };
        if tag_end_offset > 0 && after_prefix.as_bytes()[tag_end_offset - 1] == b'/' {
            remaining = &after_prefix[tag_end_offset + 1..];
            continue;
        }
        let body_start = &after_prefix[tag_end_offset + 1..];
        if let Some(close_index) = body_start.find(&close) {
            results.push(body_start[..close_index].to_string());
            remaining = &body_start[close_index + close.len()..];
        } else {
            break;
        }
    }
    results
}

pub fn extract_xml_tag(xml: &str, tag: &str) -> String {
    extract_xml_blocks(xml, tag)
        .into_iter()
        .next()
        .map(|raw| unescape_xml(&raw))
        .unwrap_or_default()
}

pub fn extract_xml_tag_list(xml: &str, tag: &str) -> Vec<String> {
    extract_xml_blocks(xml, tag)
        .into_iter()
        .map(|raw| unescape_xml(&raw))
        .collect()
}

pub fn build_batch_delete_xml(keys: &[String]) -> String {
    let mut xml = String::from("<Delete><Quiet>true</Quiet>");
    for object_key in keys {
        xml.push_str("<Object><Key>");
        xml.push_str(&escape_xml(object_key));
        xml.push_str("</Key></Object>");
    }
    xml.push_str("</Delete>");
    xml
}

pub fn build_cors_xml(allowed_origins: &[String]) -> String {
    let origins: Vec<String> = allowed_origins
        .iter()
        .map(|origin| origin.trim().to_string())
        .filter(|origin| !origin.is_empty())
        .collect();
    let effective_origins = if origins.is_empty() {
        vec!["*".to_string()]
    } else {
        origins
    };
    let mut xml = String::from(
        "<CORSConfiguration><CORSRule><ID>tasknexus-direct-upload</ID>",
    );
    for origin in &effective_origins {
        xml.push_str("<AllowedOrigin>");
        xml.push_str(&escape_xml(origin));
        xml.push_str("</AllowedOrigin>");
    }
    for method in ["GET", "PUT", "POST", "DELETE", "HEAD"] {
        xml.push_str("<AllowedMethod>");
        xml.push_str(method);
        xml.push_str("</AllowedMethod>");
    }
    xml.push_str("<AllowedHeader>*</AllowedHeader>");
    for header_name in [
        "ETag",
        "Content-Length",
        "x-cos-request-id",
        "x-cos-version-id",
    ] {
        xml.push_str("<ExposeHeader>");
        xml.push_str(header_name);
        xml.push_str("</ExposeHeader>");
    }
    xml.push_str("<MaxAgeSeconds>600</MaxAgeSeconds></CORSRule></CORSConfiguration>");
    xml
}

pub fn build_complete_multipart_xml(parts: &[(usize, String)]) -> String {
    let mut xml = String::from("<CompleteMultipartUpload>");
    for (part_number, etag) in parts {
        let quoted_etag = format!("\"{}\"", etag.trim_matches('"'));
        xml.push_str("<Part><PartNumber>");
        xml.push_str(&part_number.to_string());
        xml.push_str("</PartNumber><ETag>");
        xml.push_str(&escape_xml(&quoted_etag));
        xml.push_str("</ETag></Part>");
    }
    xml.push_str("</CompleteMultipartUpload>");
    xml
}

pub fn parse_cos_error_xml(xml: &str) -> (String, String) {
    let code = extract_xml_tag(xml, "Code");
    let message = extract_xml_tag(xml, "Message");
    (code, message)
}

pub fn parse_acl_grants_xml(xml: &str) -> String {
    let mut has_public_read = false;
    let mut has_public_write = false;
    for grant in extract_xml_blocks(xml, "Grant") {
        let uri = extract_xml_tag(&grant, "URI");
        let permission = extract_xml_tag(&grant, "Permission").to_ascii_uppercase();
        if uri.ends_with("/global/AllUsers") {
            if matches!(permission.as_str(), "READ" | "FULL_CONTROL") {
                has_public_read = true;
            }
            if matches!(permission.as_str(), "WRITE" | "FULL_CONTROL") {
                has_public_write = true;
            }
        }
    }
    if has_public_read && has_public_write {
        "public-read-write".to_string()
    } else if has_public_read {
        "public-read".to_string()
    } else {
        "private".to_string()
    }
}

pub fn parse_remote_buckets_xml(xml: &str, default_region: &str) -> Vec<Value> {
    extract_xml_blocks(xml, "Bucket")
        .into_iter()
        .map(|block| {
            let location = extract_xml_tag(&block, "Location");
            let region = if location.is_empty() {
                default_region.to_string()
            } else {
                location
            };
            json!({
                "bucket_name": extract_xml_tag(&block, "Name"),
                "region": region,
                "creation_date": extract_xml_tag(&block, "CreationDate")
            })
        })
        .collect()
}

pub fn parse_object_versions_xml(xml: &str, target_key: &str) -> Vec<Value> {
    let mut versions = Vec::new();
    for block in extract_xml_blocks(xml, "Version") {
        if extract_xml_tag(&block, "Key") != target_key {
            continue;
        }
        let storage_class = extract_xml_tag(&block, "StorageClass");
        let last_modified = extract_xml_tag(&block, "LastModified");
        let mtime_ms = DateTime::parse_from_rfc3339(&last_modified)
            .map(|parsed| parsed.timestamp_millis())
            .unwrap_or(0);
        versions.push(json!({
            "version_id": extract_xml_tag(&block, "VersionId"),
            "is_latest": extract_xml_tag(&block, "IsLatest").eq_ignore_ascii_case("true"),
            "size": extract_xml_tag(&block, "Size").parse::<i64>().unwrap_or(0),
            "etag": extract_xml_tag(&block, "ETag").trim_matches('"').to_string(),
            "storage_class": if storage_class.is_empty() { "STANDARD".to_string() } else { storage_class },
            "mtime_ms": mtime_ms
        }));
    }
    versions
}

pub fn parse_cors_rules_xml(xml: &str) -> Vec<Value> {
    extract_xml_blocks(xml, "CORSRule")
        .into_iter()
        .map(|block| {
            let max_age_text = extract_xml_tag(&block, "MaxAgeSeconds");
            let max_age = max_age_text.parse::<i64>().unwrap_or(0);
            json!({
                "ID": extract_xml_tag(&block, "ID"),
                "AllowedOrigin": extract_xml_tag_list(&block, "AllowedOrigin"),
                "AllowedMethod": extract_xml_tag_list(&block, "AllowedMethod"),
                "AllowedHeader": extract_xml_tag_list(&block, "AllowedHeader"),
                "ExposeHeader": extract_xml_tag_list(&block, "ExposeHeader"),
                "MaxAgeSeconds": max_age
            })
        })
        .collect()
}

pub fn evaluate_cors_ready(rules: &[Value], expected_origin: &str) -> bool {
    let required: HashSet<&str> = ["GET", "PUT", "POST", "HEAD"].into_iter().collect();
    let trimmed_expected = expected_origin.trim();
    for rule in rules {
        let origins: Vec<String> = match rule.get("AllowedOrigin") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            Some(Value::String(single)) => vec![single.clone()],
            _ => Vec::new(),
        };
        let methods: HashSet<String> = match rule.get("AllowedMethod") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .map(|method| method.to_ascii_uppercase())
                .collect(),
            Some(Value::String(single)) => [single.to_ascii_uppercase()].into_iter().collect(),
            _ => HashSet::new(),
        };
        let origin_matched = origins.iter().any(|origin| origin == "*")
            || (!trimmed_expected.is_empty() && origins.iter().any(|origin| origin == trimmed_expected));
        let methods_matched = required
            .iter()
            .all(|method| methods.contains(*method));
        if origin_matched && methods_matched {
            return true;
        }
    }
    false
}

pub fn normalize_storage_class(value: &str) -> String {
    let cleaned = value.trim();
    if cleaned.is_empty() || cleaned.eq_ignore_ascii_case("DEFAULT") {
        String::new()
    } else {
        cleaned.to_string()
    }
}

pub fn map_saz_to_maz_storage_class(storage_class: &str) -> Option<&'static str> {
    match storage_class.trim() {
        "STANDARD" => Some("MAZ_STANDARD"),
        "STANDARD_IA" => Some("MAZ_STANDARD_IA"),
        "INTELLIGENT_TIERING" => Some("MAZ_INTELLIGENT_TIERING"),
        _ => None,
    }
}
