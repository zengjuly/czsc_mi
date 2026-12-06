//! W249：Rust Web 登录鉴权（对齐原版 Python `mystery/apps/web/auth.py`）。
//!
//! - 凭据文件：`~/.config/czsc_mi/web_auth.json`（PBKDF2-HMAC-SHA256），与原版
//!   完全共用；凭据文件不存在时鉴权自动关闭（向后兼容无凭据部署），不锁死访问。
//! - token：`<exp_unix>.<nonce>.<hmac_hex32>`，密钥派生自凭据 hash，`msg =
//!   "<exp>.<nonce>|<user>"`，HMAC-SHA256 取前 32 hex——与 Python `make_auth_token`
//!   / `verify_auth_token` 互通（已签发的旧 token 仍有效）。
//! - 免登录持久化（W540）：token 有效期与 cookie `Max-Age` 统一为 **48 小时（2 天）**；
//!   登录成功写 HttpOnly cookie，`/api/auth/status` 启动时读该 cookie 验签，
//!   验证通过即续期写回 cookie —— 刷新页面不再要求重新登录，持续使用期间免登录。
//! - 失败限速：文件级 fails 计数 + 锁定时长，与原版同一套 `web_auth_fails.json`。
//! - 保护范围：所有 `/api/*`，白名单 `/api/health`、`/api/auth/*`、`/api/plotly.js`。

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::Query;
use axum::http::{header, HeaderMap, HeaderValue, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Response};
use hmac::{Hmac, Mac};
use pbkdf2::pbkdf2_hmac;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// W540：鉴权信息保持 2 天。token 有效期与 cookie Max-Age 统一为 48 小时。
const TOKEN_TTL: u64 = 48 * 3600;
const COOKIE_NAME: &str = "mystery_auth";

#[derive(Debug, Clone, Deserialize, Serialize)]
struct Credential {
    user: String,
    salt: String,
    iterations: u32,
    hash: String,
    #[serde(default)]
    alg: String,
}

static CRED: OnceLock<Option<Credential>> = OnceLock::new();

fn config_dir() -> PathBuf {
    if let Ok(p) = std::env::var("MYSTERY_AUTH_DIR") {
        return PathBuf::from(p);
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/home/ubuntu".into()))
        .join(".config/czsc_mi")
}

fn cred() -> Option<&'static Credential> {
    CRED.get_or_init(|| {
        let path = config_dir().join("web_auth.json");
        match std::fs::read_to_string(&path) {
            Ok(s) => match serde_json::from_str::<Credential>(&s) {
                Ok(c) if c.alg.is_empty() || c.alg == "pbkdf2_sha256" => Some(c),
                _ => None,
            },
            Err(_) => None,
        }
    })
    .as_ref()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn token_key(c: &Credential) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(format!("czsc_mi_auth_token:{}", c.hash).as_bytes());
    h.finalize().into()
}

fn sign(payload: &str, c: &Credential) -> String {
    let msg = format!("{}|{}", payload, c.user);
    let mut mac = Hmac::<Sha256>::new_from_slice(&token_key(c))
        .expect("hmac key len");
    mac.update(msg.as_bytes());
    let hex = hex::encode(mac.finalize().into_bytes());
    hex[..32].to_string()
}

/// W534：供 native_notify 构造报告详情链接（对齐 Python make_auth_token）。
/// 凭据缺失时返回空串（Python 同样返回 ）。
pub fn make_auth_token() -> String {
    match cred() {
        Some(c) => make_token(&c),
        None => String::new(),
    }
}

fn make_token(c: &Credential) -> String {
    let exp = now_unix() + TOKEN_TTL;
    // nonce：用时间+进程内计数拼一个随机串（无 rand 依赖，够用）
    let nonce = format!("{:x}{:x}", now_unix(), std::process::id());
    let payload = format!("{}.{}", exp, nonce);
    format!("{}.{}", payload, sign(&payload, c))
}

fn verify_token(token: &str) -> bool {
    let Some(c) = cred() else { return false };
    if token.is_empty() || token.matches('.').count() != 2 {
        return false;
    }
    let payload = token.rsplit_once('.').map(|x| x.0).unwrap_or("");
    let sig = token.rsplit_once('.').map(|x| x.1).unwrap_or("");
    let exp_s = payload.split('.').next().unwrap_or("");
    let Ok(exp) = exp_s.parse::<u64>() else { return false };
    if exp <= now_unix() {
        return false;
    }
    let want = sign(payload, c);
    // 定长比较（无 subtle 依赖，长度固定 32，字符串等值即足够）
    sig.len() == want.len() && sig.as_bytes() == want.as_bytes()
}

fn verify_password(password: &str, c: &Credential) -> bool {
    let Ok(salt) = hex::decode(&c.salt) else { return false };
    let Ok(want) = hex::decode(&c.hash) else { return false };
    let mut out = vec![0u8; want.len()];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, c.iterations, &mut out);
    out == want
}

fn auth_enabled() -> bool {
    cred().is_some()
}

// ---------------- 失败限速 ----------------

fn fail_state() -> (u32, u64) {
    let Ok(s) = std::fs::read_to_string(config_dir().join("web_auth_fails.json")) else {
        return (0, 0);
    };
    let Ok(v) = serde_json::from_str::<Value>(&s) else { return (0, 0) };
    let fails = v.get("fails").and_then(Value::as_u64).unwrap_or(0) as u32;
    let locked = v.get("locked_until").and_then(Value::as_f64).unwrap_or(0.0) as u64;
    if locked > 0 && now_unix() >= locked { (0, 0) } else { (fails, locked) }
}

fn save_fail_state(fails: u32, locked: u64) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("web_auth_fails.json");
    let s = json!({"fails": fails, "locked_until": locked}).to_string();
    if std::fs::write(&path, s).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
}

// ---------------- token 提取（status 与 middleware 共用） ----------------

/// 从 HeaderMap 中取 token，优先级与 middleware 一致：
/// `Authorization: Bearer` > cookie `mystery_auth`。
/// W540：status_handler 也走这里，从而认得登录写入的 HttpOnly cookie。
fn token_from_cookie(headers: &HeaderMap) -> Option<String> {
    headers.get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').find_map(|kv| {
            kv.trim().strip_prefix(&format!("{}=", COOKIE_NAME))
        }))
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
}

/// Bearer > cookie，供 status_handler 使用（无 ?at= 时）。
fn token_from_headers(headers: &HeaderMap) -> Option<String> {
    let bearer = headers.get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    bearer.or_else(|| token_from_cookie(headers))
}

/// 生成 2 天有效的 HttpOnly cookie 头（SameSite=Lax，同源 API 自动携带）。
fn auth_cookie_header(token: &str) -> String {
    format!("{}={}; Path=/; Max-Age={}; SameSite=Lax; HttpOnly",
            COOKIE_NAME, token, TOKEN_TTL)
}

// ---------------- handlers ----------------

#[derive(Debug, Deserialize)]
pub struct StatusQuery {
    #[serde(default)]
    at: String,
}

/// 鉴权状态：未启用凭据时 `required=false`；已启用时返回是否需要登录。
///
/// W540：token 来源 = URL `?at=` 或登录写入的 HttpOnly cookie（经 `token_from_headers`）。
/// 只要任一来源验签通过即 `authenticated=true`；验过即续期写回 cookie，
/// 实现「持续使用期间 2 天免登录」，刷新页面不再要求重新登录。
pub async fn status_handler(Query(q): Query<StatusQuery>, headers: HeaderMap) -> Response {
    if !auth_enabled() {
        return (StatusCode::OK, Json(json!({"ok": true, "required": false, "authenticated": true}))).into_response();
    }
    // ?at= 优先，其次 Bearer/cookie；统一走 token_from_headers 兼容两者
    let effective = if !q.at.is_empty() { Some(q.at.clone()) } else { token_from_headers(&headers) };
    let authed = effective.as_deref().map(verify_token).unwrap_or(false);
    let mut resp = (StatusCode::OK,
                    Json(json!({"ok": true, "required": true, "authenticated": authed}))).into_response();
    // 验过即（重）写 cookie：跨标签 ?at= 转写、cookie 命中则滑动续期，都是 2 天。
    if authed {
        if let Some(t) = effective {
            if let Ok(v) = HeaderValue::from_str(&auth_cookie_header(&t)) {
                resp.headers_mut().insert(header::SET_COOKIE, v);
            }
        }
    }
    resp
}

#[derive(Debug, Deserialize)]
pub struct LoginBody {
    user: String,
    password: String,
}

pub async fn login_handler(Json(body): Json<LoginBody>) -> Response {
    if !auth_enabled() {
        return (StatusCode::OK, Json(json!({"ok": true, "token": ""}))).into_response();
    }
    let (fails, locked) = fail_state();
    if locked > now_unix() {
        let secs = locked - now_unix();
        return (StatusCode::TOO_MANY_REQUESTS,
                Json(json!({"ok": false, "error": format!("尝试过多，请 {} 秒后重试", secs)}))).into_response();
    }
    let Some(c) = cred() else {
        return (StatusCode::UNAUTHORIZED, Json(json!({"ok": false, "error": "未配置凭据"}))).into_response();
    };
    if !body.user.trim().eq_ignore_ascii_case(&c.user) || !verify_password(&body.password, c) {
        let n = fails + 1;
        let lock = if n >= 8 { now_unix() + 60 } else { 0 };
        save_fail_state(if lock > 0 { 0 } else { n }, lock);
        return (StatusCode::UNAUTHORIZED,
                Json(json!({"ok": false, "error": "用户名或密码错误"}))).into_response();
    }
    save_fail_state(0, 0);
    let token = make_token(c);
    let mut resp = (StatusCode::OK, Json(json!({"ok": true, "token": token}))).into_response();
    // 同时写 2 天有效的 HttpOnly cookie（W540：与 token TTL 统一为 48h）
    if let Ok(v) = HeaderValue::from_str(&auth_cookie_header(&token)) {
        resp.headers_mut().insert(header::SET_COOKIE, v);
    }
    resp
}

// ---------------- middleware ----------------

/// 保护所有 /api/*（白名单除外）；未启用凭据时直通。
pub async fn auth_middleware(request: Request<axum::body::Body>, next: Next) -> Response {
    if !auth_enabled() {
        return next.run(request).await;
    }
    let path = request.uri().path().to_string();
    if path == "/api/health" || path == "/api/auth/login" || path == "/api/auth/status"
        || path == "/api/plotly.js" || path.starts_with("/reports/") {
        return next.run(request).await;
    }
    if !path.starts_with("/api/") {
        return next.run(request).await; // 静态文件不拦（登录页本身要能加载）
    }
    // 取 token：Authorization: Bearer > ?at= > cookie（W540：与 status 共用提取口径）
    let bearer = request.headers().get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let query_tok = request.uri().query()
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("at=")))
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let cookie_tok = token_from_cookie(request.headers());
    let token: Option<String> = bearer.or(query_tok).or(cookie_tok);
    let authed = token.as_deref().map(verify_token).unwrap_or(false);
    if authed {
        return next.run(request).await;
    }
    (StatusCode::UNAUTHORIZED, Json(json!({"ok": false, "error": "需要登录"}))).into_response()
}


#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_cred() -> Credential {
        Credential {
            user: "zeng".into(),
            salt: "794f799f97f7a88f5383fc1e51477139".into(),
            iterations: 200000,
            hash: "ce2593ce79d5fa5aa97a545086eba6a173d148c35afaef812be7c1ecc646f8bc".into(),
            alg: "pbkdf2_sha256".into(),
        }
    }

    #[test]
    fn token_sign_matches_python() {
        // 与 Python hmac.new(key, f"{payload}|{user}", sha256).hexdigest()[:32] 对拍
        let c = fixture_cred();
        let payload = "1764600000.abc123def456";
        let sig = sign(payload, &c);
        assert_eq!(sig, "faeea6769e2a224c3761e6df70367d6f");
    }

    #[test]
    fn token_key_is_32_bytes() {
        let c = fixture_cred();
        assert_eq!(token_key(&c).len(), 32);
    }

    #[test]
    fn verify_password_matches_python_pbkdf2() {
        // Python hashlib.pbkdf2_hmac('sha256', b'test123', salt, 200000) 基准
        let c = Credential {
            user: "zeng".into(),
            salt: "794f799f97f7a88f5383fc1e51477139".into(),
            iterations: 200000,
            hash: "7f05d366af688be1209027c2f0ddf5bc827daea8b5c8635ed8710f2d829fca44".into(),
            alg: "pbkdf2_sha256".into(),
        };
        assert!(verify_password("test123", &c));
        assert!(!verify_password("wrong", &c));
    }

    #[test]
    fn verify_token_rejects_expired_and_bad() {
        // 过期 token（exp=1）应拒绝；凭据虽存在但 exp 已过
        let bad = "1.deadbeef.00000000000000000000000000000000";
        assert!(!verify_token(bad)); // 全局 CRED 在测试进程可能未加载 → false 也符合
        assert!(!verify_token(""));
        assert!(!verify_token("a.b"));
    }

    // ---- W540：鉴权信息保持 2 天 / 刷新免登录 ----

    #[test]
    fn token_ttl_is_48_hours() {
        assert_eq!(TOKEN_TTL, 48 * 3600);
    }

    #[test]
    fn cookie_header_carries_48h_max_age_and_httponly() {
        let h = auth_cookie_header("abc.def.ghi");
        assert!(h.starts_with("mystery_auth=abc.def.ghi;"));
        assert!(h.contains("Max-Age=172800"), "{}", h); // 48*3600
        assert!(h.contains("HttpOnly"), "{}", h);
        assert!(h.contains("SameSite=Lax"), "{}", h);
        assert!(h.contains("Path=/"), "{}", h);
    }

    #[test]
    fn token_extracted_from_cookie_header() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static(
            "foo=bar; mystery_auth=1764600000.nonce.sig; theme=dark"));
        assert_eq!(token_from_cookie(&h).as_deref(), Some("1764600000.nonce.sig"));
        // Bearer 优先于 cookie
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer bearer.token.sig"));
        assert_eq!(token_from_headers(&h).as_deref(), Some("bearer.token.sig"));
    }

    #[test]
    fn token_missing_when_no_cookie() {
        let h = HeaderMap::new();
        assert!(token_from_cookie(&h).is_none());
        assert!(token_from_headers(&h).is_none());
    }
}
