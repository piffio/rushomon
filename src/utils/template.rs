use crate::utils::device::{DeviceType, detect_device};
use minijinja::machinery::{Instruction, Instructions, ast, get_compiled_template, parse};
use minijinja::syntax::SyntaxConfig;
use minijinja::value::ValueKind;
use minijinja::{Environment, Template, UndefinedBehavior, value::Serde};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};
use worker::Request;

// Keep the template helper in frontend/src/lib/components/LinkModal.svelte in sync
// whenever template context fields, functions, or filters change.

pub const MAX_TEMPLATE_SOURCE_BYTES: usize = 4 * 1024;
pub const MAX_RENDERED_URL_BYTES: usize = 8 * 1024;
pub const TEMPLATE_FUEL: u64 = 10_000;
const TEMPLATE_RECURSION_LIMIT: usize = 32;
const ALLOWED_TEMPLATE_FILTERS: &[&str] = &[
    "default",
    "urlencode",
    "lower",
    "upper",
    "trim",
    "int",
    "float",
    "string",
    "bool",
    "round",
    "length",
    "join",
    "first",
    "random",
    "dateformat",
    "timeformat",
    "datetimeformat",
];
const ALLOWED_TEMPLATE_TESTS: &[&str] = &["defined", "undefined", "none"];
const ALLOWED_TEMPLATE_FUNCTIONS: &[&str] = &["now", "randrange"];
const ALLOWED_HEADERS: &[&str] = &[
    "accept",
    "accept-language",
    "dnt",
    "referer",
    "sec-ch-ua",
    "sec-ch-ua-mobile",
    "sec-ch-ua-platform",
    "sec-fetch-dest",
    "sec-fetch-mode",
    "user-agent",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateError {
    SourceTooLong,
    InvalidSyntax,
    UnsupportedFeature,
    RenderFailed,
    OutputTooLong,
    InvalidRequest,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::SourceTooLong => "Template must be 4096 bytes or less",
            Self::InvalidSyntax => "Invalid template syntax",
            Self::UnsupportedFeature => {
                "Template uses unsupported syntax, filters, functions, tests, or method/object calls"
            }
            Self::RenderFailed => "Template could not be rendered",
            Self::OutputTooLong => "Rendered URL exceeds 8192 bytes",
            Self::InvalidRequest => "Request context is unavailable",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for TemplateError {}

#[derive(Debug, Clone, Serialize)]
pub struct TemplateContext {
    pub request: TemplateRequestContext,
    pub link: TemplateLinkContext,
}

#[derive(Debug, Clone, Serialize)]
pub struct TemplateRequestContext {
    pub url: String,
    pub method: String,
    pub scheme: String,
    pub host: String,
    pub path: String,
    pub query_string: String,
    pub query: BTreeMap<String, String>,
    pub query_all: BTreeMap<String, Vec<String>>,
    pub headers: BTreeMap<String, String>,
    pub user_agent: String,
    pub referrer: String,
    pub accept_language: String,
    pub country: String,
    pub city: String,
    pub device: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TemplateLinkContext {
    pub short_code: String,
    pub hostname: String,
    pub is_custom_domain: bool,
}

impl TemplateContext {
    /// Build the safe request context exposed to redirect templates.
    ///
    /// # Errors
    ///
    /// Returns `TemplateError::InvalidRequest` when the request URL cannot be parsed.
    pub fn from_request(
        request: &Request,
        short_code: &str,
        is_custom_domain: bool,
    ) -> Result<Self, TemplateError> {
        let url = request.url().map_err(|_| TemplateError::InvalidRequest)?;
        let mut query = BTreeMap::new();
        let mut query_all: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (key, value) in url.query_pairs() {
            query.insert(key.to_string(), value.to_string());
            query_all
                .entry(key.to_string())
                .or_default()
                .push(value.to_string());
        }

        let headers = collect_safe_headers(request.headers().entries());
        let header = |name: &str| headers.get(name).cloned().unwrap_or_default();
        let user_agent = header("user-agent");
        let device = if user_agent.is_empty() {
            DeviceType::Other
        } else {
            detect_device(&user_agent)
        };
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();

        Ok(Self {
            request: TemplateRequestContext {
                url: url.to_string(),
                method: request.method().to_string(),
                scheme: url.scheme().to_string(),
                host: host.clone(),
                path: url.path().to_string(),
                query_string: url.query().unwrap_or_default().to_string(),
                query,
                query_all,
                user_agent,
                referrer: header("referer"),
                accept_language: header("accept-language"),
                country: request
                    .headers()
                    .get("CF-IPCountry")
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                city: request
                    .headers()
                    .get("CF-IPCity")
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                headers,
                device: device.as_str().to_string(),
            },
            link: TemplateLinkContext {
                short_code: short_code.to_string(),
                hostname: host,
                is_custom_domain,
            },
        })
    }
}

/// Validate template source length and syntax without rendering it.
///
/// # Errors
///
/// Returns `TemplateError::SourceTooLong`, `TemplateError::InvalidSyntax`, or
/// `TemplateError::UnsupportedFeature`.
pub fn validate_redirect_template(source: &str) -> Result<(), TemplateError> {
    validate_source_length(source)?;
    validate_template_syntax(source)?;
    let environment = template_environment();
    let template = environment
        .template_from_str(source)
        .map_err(|_| TemplateError::InvalidSyntax)?;
    validate_compiled_template(&template)
}

/// Render a redirect template into a capped output buffer.
///
/// # Errors
///
/// Returns `TemplateError` when the source is invalid, rendering fails, or output is too long.
pub fn render_redirect_template(
    source: &str,
    context: &TemplateContext,
) -> Result<String, TemplateError> {
    validate_source_length(source)?;
    validate_template_syntax(source)?;
    let environment = template_environment();
    let template = environment
        .template_from_str(source)
        .map_err(|_| TemplateError::InvalidSyntax)?;
    validate_compiled_template(&template)?;
    let mut output = CappedWriter::new(MAX_RENDERED_URL_BYTES);
    template
        .render_captured_to(Serde(context), &mut output)
        .map_err(|_| {
            if output.exceeded {
                TemplateError::OutputTooLong
            } else {
                TemplateError::RenderFailed
            }
        })?;
    Ok(output.value)
}

fn validate_template_syntax(source: &str) -> Result<(), TemplateError> {
    let parsed = parse(source, "template", SyntaxConfig::default())
        .map_err(|_| TemplateError::InvalidSyntax)?;
    validate_stmt(&parsed)
}

fn validate_statements(statements: &[ast::Stmt<'_>]) -> Result<(), TemplateError> {
    for statement in statements {
        validate_stmt(statement)?;
    }
    Ok(())
}

fn validate_stmt(statement: &ast::Stmt<'_>) -> Result<(), TemplateError> {
    match statement {
        ast::Stmt::Template(template) => validate_statements(&template.children),
        ast::Stmt::EmitExpr(emit) => validate_expr(&emit.expr),
        ast::Stmt::EmitRaw(_) => Ok(()),
        ast::Stmt::ForLoop(for_loop) => {
            if for_loop.recursive {
                return Err(TemplateError::UnsupportedFeature);
            }
            validate_expr(&for_loop.target)?;
            validate_expr(&for_loop.iter)?;
            if let Some(filter_expr) = &for_loop.filter_expr {
                validate_expr(filter_expr)?;
            }
            validate_statements(&for_loop.body)?;
            validate_statements(&for_loop.else_body)
        }
        ast::Stmt::IfCond(if_cond) => {
            validate_expr(&if_cond.expr)?;
            validate_statements(&if_cond.true_body)?;
            validate_statements(&if_cond.false_body)
        }
        ast::Stmt::Set(set) => {
            validate_expr(&set.target)?;
            validate_expr(&set.expr)
        }
        ast::Stmt::SetBlock(set_block) => {
            validate_expr(&set_block.target)?;
            if let Some(filter) = &set_block.filter {
                validate_expr(filter)?;
            }
            validate_statements(&set_block.body)
        }
        _ => Err(TemplateError::UnsupportedFeature),
    }
}

fn validate_call_args(args: &[ast::CallArg<'_>]) -> Result<(), TemplateError> {
    for arg in args {
        match arg {
            ast::CallArg::Pos(expr) | ast::CallArg::Kwarg(_, expr) => validate_expr(expr)?,
            ast::CallArg::PosSplat(_) | ast::CallArg::KwargSplat(_) => {
                return Err(TemplateError::UnsupportedFeature);
            }
        }
    }
    Ok(())
}

fn validate_expr(expr: &ast::Expr<'_>) -> Result<(), TemplateError> {
    match expr {
        ast::Expr::Var(_) | ast::Expr::Const(_) => Ok(()),
        ast::Expr::Slice(slice) => {
            validate_expr(&slice.expr)?;
            for expr in [&slice.start, &slice.stop, &slice.step]
                .into_iter()
                .flatten()
            {
                validate_expr(expr)?;
            }
            Ok(())
        }
        ast::Expr::UnaryOp(unary) => validate_expr(&unary.expr),
        ast::Expr::BinOp(bin_op) => {
            if matches!(
                bin_op.op,
                ast::BinOpKind::Add | ast::BinOpKind::Mul | ast::BinOpKind::Concat
            ) {
                return Err(TemplateError::UnsupportedFeature);
            }
            validate_expr(&bin_op.left)?;
            validate_expr(&bin_op.right)
        }
        ast::Expr::Compare(compare) => {
            validate_expr(&compare.expr)?;
            for op in &compare.ops {
                validate_expr(&op.expr)?;
            }
            Ok(())
        }
        ast::Expr::IfExpr(if_expr) => {
            validate_expr(&if_expr.test_expr)?;
            validate_expr(&if_expr.true_expr)?;
            if let Some(false_expr) = &if_expr.false_expr {
                validate_expr(false_expr)?;
            }
            Ok(())
        }
        ast::Expr::Filter(filter) => {
            if !ALLOWED_TEMPLATE_FILTERS.contains(&filter.name) {
                return Err(TemplateError::UnsupportedFeature);
            }
            if let Some(expr) = &filter.expr {
                validate_expr(expr)?;
            }
            validate_call_args(&filter.args)
        }
        ast::Expr::Test(test) => {
            if !ALLOWED_TEMPLATE_TESTS.contains(&test.name) {
                return Err(TemplateError::UnsupportedFeature);
            }
            validate_expr(&test.expr)?;
            validate_call_args(&test.args)
        }
        ast::Expr::GetAttr(get_attr) => validate_expr(&get_attr.expr),
        ast::Expr::GetItem(get_item) => {
            validate_expr(&get_item.expr)?;
            validate_expr(&get_item.subscript_expr)
        }
        ast::Expr::Call(call) => {
            let ast::Expr::Var(function) = &call.expr else {
                return Err(TemplateError::UnsupportedFeature);
            };
            if !ALLOWED_TEMPLATE_FUNCTIONS.contains(&function.id) {
                return Err(TemplateError::UnsupportedFeature);
            }
            validate_call_args(&call.args)
        }
        ast::Expr::List(_) | ast::Expr::Tuple(_) | ast::Expr::Map(_) => {
            Err(TemplateError::UnsupportedFeature)
        }
    }
}

fn validate_compiled_template(template: &Template<'_, '_>) -> Result<(), TemplateError> {
    let compiled = get_compiled_template(template);
    validate_instructions(&compiled.instructions)?;
    for instructions in compiled.blocks.values() {
        validate_instructions(instructions)?;
    }
    Ok(())
}

fn validate_instructions(instructions: &Instructions<'_>) -> Result<(), TemplateError> {
    for index in 0.. {
        let Some(instruction) = instructions.get(index) else {
            break;
        };
        let unsupported = match instruction {
            Instruction::ApplyFilter(name, _, _) => !ALLOWED_TEMPLATE_FILTERS.contains(name),
            Instruction::PerformTest(name, _, _) => !ALLOWED_TEMPLATE_TESTS.contains(name),
            Instruction::CallFunction(name, _) => !ALLOWED_TEMPLATE_FUNCTIONS.contains(name),
            Instruction::LoadConst(value) => match value.kind() {
                ValueKind::Seq | ValueKind::Iterable => true,
                ValueKind::Map => !value.is_kwargs(),
                _ => false,
            },
            Instruction::CallMethod(_, _)
            | Instruction::CallObject(_)
            | Instruction::BuildList(_)
            | Instruction::BuildTuple(_)
            | Instruction::BuildMap(_)
            | Instruction::Add
            | Instruction::Mul
            | Instruction::StringConcat => true,
            _ => false,
        };
        if unsupported {
            return Err(TemplateError::UnsupportedFeature);
        }
    }
    Ok(())
}

const fn validate_source_length(source: &str) -> Result<(), TemplateError> {
    if source.len() > MAX_TEMPLATE_SOURCE_BYTES {
        Err(TemplateError::SourceTooLong)
    } else {
        Ok(())
    }
}

fn template_rand_seed() -> u64 {
    rand::random()
}

fn configure_rand_seed_source() {
    static SEED_SOURCE_INIT: std::sync::Once = std::sync::Once::new();
    SEED_SOURCE_INIT.call_once(|| {
        minijinja_contrib::rand::set_seed_source(Some(template_rand_seed));
    });
}

fn template_environment() -> Environment<'static> {
    configure_rand_seed_source();
    let mut environment = Environment::empty();
    environment.add_filter("default", minijinja::filters::default);
    environment.add_filter("urlencode", minijinja::filters::urlencode);
    environment.add_filter("lower", minijinja::filters::lower);
    environment.add_filter("upper", minijinja::filters::upper);
    environment.add_filter("trim", minijinja::filters::trim);
    environment.add_filter("int", minijinja::filters::int);
    environment.add_filter("float", minijinja::filters::float);
    environment.add_filter("string", minijinja::filters::string);
    environment.add_filter("bool", minijinja::filters::bool);
    environment.add_filter("round", minijinja::filters::round);
    environment.add_filter("length", minijinja::filters::length);
    environment.add_filter("join", minijinja::filters::join);
    environment.add_filter("first", minijinja::filters::first);
    environment.add_filter("random", minijinja_contrib::filters::random);
    environment.add_filter("dateformat", minijinja_contrib::filters::dateformat);
    environment.add_filter("timeformat", minijinja_contrib::filters::timeformat);
    environment.add_filter("datetimeformat", minijinja_contrib::filters::datetimeformat);
    environment.add_test("defined", minijinja::tests::is_defined);
    environment.add_test("undefined", minijinja::tests::is_undefined);
    environment.add_test("none", minijinja::tests::is_none);
    environment.add_function("now", crate::utils::time::now_timestamp);
    environment.add_function("randrange", minijinja_contrib::globals::randrange);
    environment.set_undefined_behavior(UndefinedBehavior::Chainable);
    environment.set_recursion_limit(TEMPLATE_RECURSION_LIMIT);
    environment.set_fuel(Some(TEMPLATE_FUEL));
    environment
}

fn collect_safe_headers(
    entries: impl IntoIterator<Item = (String, String)>,
) -> BTreeMap<String, String> {
    entries
        .into_iter()
        .filter_map(|(name, value)| {
            let name = name.to_ascii_lowercase();
            ALLOWED_HEADERS
                .contains(&name.as_str())
                .then_some((name, value))
        })
        .collect()
}

struct CappedWriter {
    value: String,
    limit: usize,
    exceeded: bool,
}

impl CappedWriter {
    fn new(limit: usize) -> Self {
        Self {
            value: String::with_capacity(limit.min(256)),
            limit,
            exceeded: false,
        }
    }
}

impl Write for CappedWriter {
    fn write(&mut self, value: &[u8]) -> io::Result<usize> {
        if self.value.len().saturating_add(value.len()) > self.limit {
            self.exceeded = true;
            return Err(io::Error::other("rendered URL exceeds output limit"));
        }
        let value = std::str::from_utf8(value).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "template output is not UTF-8")
        })?;
        self.value.push_str(value);
        Ok(value.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> TemplateContext {
        TemplateContext {
            request: TemplateRequestContext {
                url: "https://sho.rt/code?q=hello%20world".to_string(),
                method: "GET".to_string(),
                scheme: "https".to_string(),
                host: "sho.rt".to_string(),
                path: "/code".to_string(),
                query_string: "q=hello%20world".to_string(),
                query: BTreeMap::from([("q".to_string(), "hello world".to_string())]),
                query_all: BTreeMap::from([(
                    "q".to_string(),
                    vec!["first".to_string(), "hello world".to_string()],
                )]),
                headers: BTreeMap::from([("accept-language".to_string(), "en-CA".to_string())]),
                user_agent: "test-agent".to_string(),
                referrer: String::new(),
                accept_language: "en-CA".to_string(),
                country: "CA".to_string(),
                city: "Montreal".to_string(),
                device: "desktop".to_string(),
            },
            link: TemplateLinkContext {
                short_code: "code".to_string(),
                hostname: "sho.rt".to_string(),
                is_custom_domain: false,
            },
        }
    }

    #[test]
    fn renders_request_context_and_control_flow() {
        let rendered = render_redirect_template(
            "https://example.com/{{ request.country | lower }}{% if request.device == 'desktop' %}/desktop{% endif %}",
            &context(),
        )
        .unwrap();
        assert_eq!(rendered, "https://example.com/ca/desktop");
    }

    #[test]
    fn missing_values_are_chainable_and_render_empty() {
        let rendered = render_redirect_template(
            "https://example.com/?q={{ request.query.missing.value }}&header={{ request.headers.missing }}",
            &context(),
        )
        .unwrap();
        assert_eq!(rendered, "https://example.com/?q=&header=");
    }

    #[test]
    fn urlencode_filter_encodes_request_values() {
        let rendered = render_redirect_template(
            "https://example.com/?q={{ request.query.q | urlencode }}",
            &context(),
        )
        .unwrap();
        assert_eq!(rendered, "https://example.com/?q=hello%20world");
    }

    #[test]
    fn supported_core_filters_render() {
        let rendered = render_redirect_template(
            "{{ ' AbC ' | trim | lower }}|{{ 'ab' | upper }}|{{ '42' | int }}|{{ '4.5' | float }}|{{ 42 | string }}|{{ 1 | bool }}|{{ 4.56 | round(1) }}|{{ request.query_all.q | length }}|{{ request.query_all.q | join(',') }}|{{ request.query_all.q | first }}",
            &context(),
        )
        .unwrap();
        assert_eq!(
            rendered,
            "abc|AB|42|4.5|42|True|4.6|2|first,hello world|first"
        );
    }

    #[test]
    fn supported_tests_and_control_flow_render() {
        let rendered = render_redirect_template(
            "{% set missing = request.query.missing %}{{ missing is undefined }}|{{ missing is defined }}|{{ none is none }}{% if request.device == 'desktop' %}|desktop{% endif %}{% for value in request.query_all.q %}|{{ value }}{% endfor %}",
            &context(),
        )
        .unwrap();
        assert_eq!(rendered, "True|False|True|desktop|first|hello world");
    }

    #[test]
    fn validation_rejects_unsupported_features() {
        for source in [
            "{{ 'x' | nosuchfilter }}",
            "{{ range(10) }}",
            "{% if request.query.q is string %}https://example.com{% endif %}",
            "{{ request.query.q.format('x') }}",
            "{% set f = now %}{{ f() }}",
            "{{ ['a'] }}",
            "{{ {'x': 1} }}",
            "{{ ('a',) }}",
            "{{ now() + 1 }}",
            "{{ 1 + 1 }}",
            "{{ 'x' * 2000 }}",
            "{{ 'a' * 2 }}",
            "{{ request.query.q ~ 'x' }}",
            "{{ 'a' ~ 'b' }}",
            "{{ 0 in ([0] * 1000000) }}",
        ] {
            assert_eq!(
                validate_redirect_template(source),
                Err(TemplateError::UnsupportedFeature),
                "source should be rejected: {source}"
            );
        }
        assert_eq!(
            render_redirect_template("{{ range(10) }}", &context()),
            Err(TemplateError::UnsupportedFeature)
        );
    }

    #[test]
    fn validation_accepts_non_allocating_numeric_operators() {
        assert_eq!(
            validate_redirect_template(
                "{{ now() - 1 }}/{{ now() // 3600 }}/{{ now() % 2 }}/{{ 2 ** 8 }}"
            ),
            Ok(())
        );
    }

    #[test]
    fn validation_rejects_unsupported_statement_forms() {
        for source in [
            "{% with x = 1 %}https://example.com{% endwith %}",
            "{% autoescape true %}https://example.com{% endautoescape %}",
            "{% filter upper %}https://example.com{% endfilter %}",
        ] {
            assert_eq!(
                validate_redirect_template(source),
                Err(TemplateError::UnsupportedFeature),
                "source should be rejected: {source}"
            );
        }
    }

    #[test]
    fn random_filter_selects_a_sequence_item() {
        let rendered =
            render_redirect_template("{{ request.query_all.q | random }}", &context()).unwrap();
        assert!(matches!(rendered.as_str(), "first" | "hello world"));
    }

    #[test]
    fn randrange_returns_a_value_within_bounds() {
        let rendered = render_redirect_template("{{ randrange(10, 20) }}", &context()).unwrap();
        let value = rendered.parse::<u8>().unwrap();
        assert!((10..20).contains(&value));
    }

    #[test]
    fn rand_seed_is_not_exposed_to_templates() {
        let rendered = render_redirect_template("{{ RAND_SEED is defined }}", &context()).unwrap();
        assert_eq!(rendered, "False");
    }

    #[test]
    fn date_and_time_filters_format_unix_timestamps() {
        let rendered = render_redirect_template(
            "{{ 0 | dateformat(format='short') }}|{{ 0 | timeformat(format='long') }}|{{ 0 | datetimeformat(format='iso') }}",
            &context(),
        )
        .unwrap();
        assert_eq!(rendered, "1970-01-01|00:00:00|1970-01-01T00:00:00+00:00");
    }

    #[test]
    fn custom_datetime_formats_use_strftime_syntax() {
        let rendered = render_redirect_template(
            "{{ 0 | dateformat(format='%Y/%m/%d') }}|{{ 0 | timeformat(format='%H:%M') }}",
            &context(),
        )
        .unwrap();
        assert_eq!(rendered, "1970/01/01|00:00");
    }

    #[test]
    fn timezone_conversion_is_not_enabled() {
        let result =
            render_redirect_template("{{ 0 | datetimeformat(tz='Europe/Vienna') }}", &context());
        assert_eq!(result, Err(TemplateError::RenderFailed));
    }

    #[test]
    fn now_returns_a_unix_timestamp() {
        let rendered =
            render_redirect_template("{{ now() | datetimeformat(format='unix') }}", &context())
                .unwrap();
        let value = rendered.parse::<i64>().unwrap();
        assert!(value > 0);
    }

    #[test]
    fn exposes_last_and_all_query_values() {
        let rendered = render_redirect_template(
            "{{ request.query.q }}|{{ request.query_all.q | join(',') }}",
            &context(),
        )
        .unwrap();
        assert_eq!(rendered, "hello world|first,hello world");
    }

    #[test]
    fn rejects_invalid_or_oversized_source() {
        assert_eq!(
            validate_redirect_template("{{ invalid"),
            Err(TemplateError::InvalidSyntax)
        );
        assert_eq!(
            validate_redirect_template(&"x".repeat(MAX_TEMPLATE_SOURCE_BYTES + 1)),
            Err(TemplateError::SourceTooLong)
        );
    }

    #[test]
    fn aborts_during_render_when_output_limit_is_exceeded() {
        let mut context = context();
        context.request.url = "x".repeat(MAX_RENDERED_URL_BYTES + 1);
        assert_eq!(
            render_redirect_template("{{ request.url }}", &context),
            Err(TemplateError::OutputTooLong)
        );
    }

    fn render_error_kind(source: &str) -> minijinja::ErrorKind {
        let environment = template_environment();
        let template = environment.template_from_str(source).unwrap();
        let context = context();
        let mut output = CappedWriter::new(MAX_RENDERED_URL_BYTES);
        template
            .render_captured_to(Serde(&context), &mut output)
            .unwrap_err()
            .kind()
    }

    fn fuel_consumed(source: &str) -> u64 {
        let environment = template_environment();
        let template = environment.template_from_str(source).unwrap();
        let context = context();
        let mut output = CappedWriter::new(MAX_RENDERED_URL_BYTES);
        let captured = template
            .render_captured_to(Serde(&context), &mut output)
            .unwrap();
        captured.state().fuel_levels().unwrap().0
    }

    fn assert_out_of_fuel(source: &str) {
        assert_eq!(render_error_kind(source), minijinja::ErrorKind::OutOfFuel);
        assert_eq!(
            render_redirect_template(source, &context()),
            Err(TemplateError::RenderFailed)
        );
    }

    #[test]
    fn representative_templates_use_a_small_fraction_of_the_fuel_budget() {
        let cases = [
            "https://example.com/{{ request.query.q | urlencode }}",
            "{% if request.device == 'mobile' %}https://m.example.com/{{ request.query.q | urlencode }}{% else %}https://example.com/{{ request.query.q | urlencode }}{% endif %}",
            "https://example.com/?q={{ request.query_all.q | join(',') | urlencode }}&date={{ now() | datetimeformat(format='iso') }}",
            "{% for value in request.query_all.q %}https://example.com/{{ value | urlencode }}{% endfor %}",
            "{% if randrange(100) < 50 %}https://a.example{% else %}https://b.example{% endif %}?bucket={{ randrange(100) }}",
        ];

        for source in cases {
            assert!(
                fuel_consumed(source) < 500,
                "representative template consumed too much fuel: {source}"
            );
        }
    }

    #[test]
    fn fuel_limits_long_loop_iterations() {
        let source = format!(
            "{{% for item in '{}' %}}{{% set value = item %}}{{% endfor %}}https://example.com",
            "x".repeat(3000)
        );
        assert_out_of_fuel(&source);
    }

    #[test]
    fn output_limit_applies_to_generated_output() {
        let source = format!(
            "{{% for item in '{}' %}}01234567890123456789012345678901234567890123456789{{% endfor %}}",
            "x".repeat(200)
        );
        assert_eq!(
            render_redirect_template(&source, &context()),
            Err(TemplateError::OutputTooLong)
        );
    }

    #[test]
    fn header_context_uses_a_fixed_allowlist() {
        let headers = collect_safe_headers([
            ("Accept-Language".to_string(), "en-CA".to_string()),
            ("Authorization".to_string(), "secret".to_string()),
            ("Cookie".to_string(), "secret".to_string()),
            ("CF-Connecting-IP".to_string(), "192.0.2.1".to_string()),
            ("True-Client-IP".to_string(), "192.0.2.1".to_string()),
            ("CF-Access-Jwt-Assertion".to_string(), "secret".to_string()),
        ]);
        assert_eq!(
            headers,
            BTreeMap::from([("accept-language".to_string(), "en-CA".to_string())])
        );
    }
}
