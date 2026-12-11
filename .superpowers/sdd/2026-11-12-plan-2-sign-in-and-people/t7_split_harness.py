"""Task 7: move oauth.rs's in-process harness to tests/common/app.rs, so
device.rs can share it."""
import re

OAUTH = 'crates/sekisho-auth/tests/oauth.rs'
APP = 'crates/sekisho-auth/tests/common/app.rs'
COMMON = 'crates/sekisho-auth/tests/common/mod.rs'

src = open(OAUTH, encoding='utf-8').read()
lines = src.split('\n')
first_test = next(i for i, l in enumerate(lines) if l.startswith('#[tokio::test]'))
uses_end = next(i for i, l in enumerate(lines) if l.startswith('const ISSUER'))
harness = '\n'.join(lines[uses_end:first_test]).rstrip('\n') + '\n'
tests = '\n'.join(lines[first_test:])

harness = re.sub(r'^const ', 'pub const ', harness, flags=re.M)
harness = re.sub(r'^struct ', 'pub struct ', harness, flags=re.M)
harness = re.sub(r'^fn ', 'pub fn ', harness, flags=re.M)
harness = re.sub(r'^async fn ', 'pub async fn ', harness, flags=re.M)
harness = re.sub(r'^    fn ', '    pub fn ', harness, flags=re.M)
harness = re.sub(r'^    async fn ', '    pub async fn ', harness, flags=re.M)


def pub_fields(text, struct):
    start = text.index(f'pub struct {struct} {{')
    end = text.index('\n}', start)
    body = re.sub(r'^    (\w+): ', r'    pub \1: ', text[start:end], flags=re.M)
    return text[:start] + body + text[end:]


for s in ['T', 'Reply', 'Tokens']:
    harness = pub_fields(harness, s)

APP_HEAD = '''//! Sekisho's sign-in routes in process, with a Dex in memory: a browser's
//! and a client's side of each request.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sekisho_auth::AuthState;
use sekisho_auth::dex::DexIdentity;
use sekisho_core::keys::{KeyState, hash_secret, random_secret};
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::session_token::{PublicKey, SessionClaims, verify};
use sekisho_hooks::cache::AuthCache;
use sekisho_store::{EnvKey, EnvironmentSpec};
use sekisho_testkit::{FakeDex, TestStore};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;

'''
open(APP, 'w', encoding='utf-8', newline='\n').write(APP_HEAD + harness)

OAUTH_HEAD = '''//! Sekisho's OAuth server, in process, with a Dex in memory.

mod common;

use std::collections::HashSet;
use std::time::Duration as StdDuration;

use axum::http::{StatusCode, header};
use common::app::*;
use sekisho_auth::dex::DexError;
use sekisho_auth::sweep::{SweepReport, check_key_owners};
use sekisho_core::keys::KeyState;
use time::Duration;
use tower::ServiceExt;
use uuid::Uuid;

'''
open(OAUTH, 'w', encoding='utf-8', newline='\n').write(OAUTH_HEAD + tests)

c = open(COMMON, encoding='utf-8').read()
old = '#![allow(dead_code)]\n'
assert c.count(old) == 1
c = c.replace(old, old + '\npub mod app;\n', 1)
open(COMMON, 'w', encoding='utf-8', newline='\n').write(c)
print('split')
