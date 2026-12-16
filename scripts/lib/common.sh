#!/bin/bash
#
# common.sh - Shared utilities for Rushomon scripts
#
# This library provides:
#   - Color output functions
#   - Progress indicators
#   - User prompt functions
#   - Config file loading/saving
#   - Logging utilities
#   - Error handling helpers
#

# Colors
export RED='\033[0;31m'
export GREEN='\033[0;32m'
export YELLOW='\033[1;33m'
export BLUE='\033[0;34m'
export CYAN='\033[0;36m'
export NC='\033[0m' # No Color

# Logging functions
info() {
  echo -e "${BLUE}[INFO]${NC} $*" >&2
}

success() {
  echo -e "${GREEN}[SUCCESS]${NC} $*" >&2
}

error() {
  echo -e "${RED}[ERROR]${NC} $*" >&2
}

warning() {
  echo -e "${YELLOW}[WARNING]${NC} $*" >&2
}

debug() {
  if [ "${DEBUG:-false}" = true ]; then
    echo -e "${CYAN}[DEBUG]${NC} $*" >&2
  fi
}

# Progress indicator
show_spinner() {
  local pid=$1
  local delay=0.1
  local spinstr='|/-\'

  while ps -p $pid > /dev/null 2>&1; do
    local temp=${spinstr#?}
    printf " [%c]  " "$spinstr"
    local spinstr=$temp${spinstr%"$temp"}
    sleep $delay
    printf "\b\b\b\b\b\b"
  done
  printf "    \b\b\b\b"
}

# User prompts
prompt_yes_no() {
  local prompt="$1"
  local default="${2:-n}"

  while true; do
    if [ "$default" = "y" ]; then
      read -p "$prompt [Y/n]: " response
      response=${response:-y}
    else
      read -p "$prompt [y/N]: " response
      response=${response:-n}
    fi

    case "$response" in
      [Yy]|[Yy][Ee][Ss])
        return 0
        ;;
      [Nn]|[Nn][Oo])
        return 1
        ;;
      *)
        warning "Please answer yes or no"
        ;;
    esac
  done
}

prompt_input() {
  local prompt="$1"
  local default="$2"
  local validation_func="${3:-}"

  while true; do
    if [ -n "$default" ]; then
      read -p "$prompt [$default]: " response
      response=${response:-$default}
    else
      read -p "$prompt: " response
    fi

    # If validation function provided, call it
    if [ -n "$validation_func" ]; then
      if $validation_func "$response"; then
        echo "$response"
        return 0
      else
        warning "Invalid input, please try again"
        continue
      fi
    else
      echo "$response"
      return 0
    fi
  done
}

prompt_secret() {
  local prompt="$1"
  local validation_func="${2:-}"

  while true; do
    read -s -p "$prompt: " response
    echo ""

    if [ -z "$response" ]; then
      warning "Secret cannot be empty"
      continue
    fi

    # If validation function provided, call it
    if [ -n "$validation_func" ]; then
      if $validation_func "$response"; then
        echo "$response"
        return 0
      else
        warning "Invalid secret, please try again"
        continue
      fi
    else
      echo "$response"
      return 0
    fi
  done
}

# Config file utilities
load_config() {
  local config_file="$1"

  if [ ! -f "$config_file" ]; then
    error "Config file not found: $config_file"
    return 1
  fi

  info "Loading configuration from $config_file"

  # Check if yq is available for proper YAML parsing
  if command -v yq &>/dev/null; then
    load_config_with_yq "$config_file"
  else
    warning "yq not found, using basic parsing (install yq for better support)"
    load_config_basic "$config_file"
  fi

  success "Configuration loaded"
}

# Print a config value, or the default if the key is missing or null.
# yq's "//" operator also replaces false. Read booleans with this function.
yq_value() {
  local config_file="$1"
  local path="$2"
  local default="$3"
  local value

  value=$(yq eval "$path" "$config_file")
  if [ "$value" = "null" ]; then
    echo "$default"
  else
    echo "$value"
  fi
}

load_config_with_yq() {
  local config_file="$1"

  # Domain configuration
  export DOMAIN_STRATEGY=$(yq eval '.domains.strategy // "single"' "$config_file")
  export MAIN_DOMAIN=$(yq eval '.domains.main // ""' "$config_file")
  export API_DOMAIN=$(yq eval '.domains.api // ""' "$config_file")
  export REDIRECT_DOMAIN=$(yq eval '.domains.redirect // ""' "$config_file")

  # OAuth configuration
  # The Worker turns a provider on if its client ID is set. A disabled provider gets an empty client ID.
  export GITHUB_ENABLED=$(yq_value "$config_file" '.oauth.github.enabled' true)
  if [ "$GITHUB_ENABLED" = true ]; then
    export GITHUB_CLIENT_ID=$(expand_env_var "$(yq eval '.oauth.github.client_id // ""' "$config_file")")
    export GITHUB_CLIENT_SECRET=$(config_secret "$config_file" '.oauth.github.client_secret' GITHUB_CLIENT_SECRET)
  else
    export GITHUB_CLIENT_ID=""
    export GITHUB_CLIENT_SECRET=""
  fi

  export GOOGLE_ENABLED=$(yq_value "$config_file" '.oauth.google.enabled' false)
  if [ "$GOOGLE_ENABLED" = true ]; then
    export GOOGLE_CLIENT_ID=$(expand_env_var "$(yq eval '.oauth.google.client_id // ""' "$config_file")")
    export GOOGLE_CLIENT_SECRET=$(config_secret "$config_file" '.oauth.google.client_secret' GOOGLE_CLIENT_SECRET)
  else
    export GOOGLE_CLIENT_ID=""
    export GOOGLE_CLIENT_SECRET=""
  fi

  # Deployment configuration
  export ENVIRONMENT_NAME=$(yq eval '.deployment.environment_name // "production"' "$config_file")
  export WORKER_NAME=$(yq eval '.deployment.worker_name // "rushomon-production"' "$config_file")
  export DOMAIN_TYPE=$(yq eval '.deployment.domain_type // "custom"' "$config_file")
  export SKIP_ROUTES=$(yq_value "$config_file" '.deployment.skip_routes' false)
  export SAVE_CONFIG=$(yq_value "$config_file" '.deployment.save_config' true)
  # If a key is missing, the value is empty. generate_wrangler_config then uses domain_type.
  export WORKERS_DEV=$(yq_value "$config_file" '.deployment.workers_dev' '')
  export PREVIEW_URLS=$(yq_value "$config_file" '.deployment.preview_urls' '')

  # Secrets
  export JWT_SECRET=$(config_secret "$config_file" '.secrets.jwt_secret' JWT_SECRET)

  # Mailgun (optional). If mailgun.enabled is true or missing and mailgun.domain is set, Mailgun is configured.
  if [ "$(yq_value "$config_file" '.mailgun.enabled' true)" = true ]; then
    export MAILGUN_DOMAIN=$(yq eval '.mailgun.domain // ""' "$config_file")
  else
    export MAILGUN_DOMAIN=""
  fi
  if [ -n "$MAILGUN_DOMAIN" ]; then
    export MAILGUN_BASE_URL=$(yq eval '.mailgun.base_url // "https://api.mailgun.net"' "$config_file")
    export MAILGUN_FROM=$(yq eval '.mailgun.from // ""' "$config_file")
    export MAILGUN_API_KEY=$(config_secret "$config_file" '.mailgun.api_key' MAILGUN_API_KEY)
  else
    export MAILGUN_BASE_URL=""
    export MAILGUN_FROM=""
    export MAILGUN_API_KEY=""
  fi

  # Polar billing (optional)
  export POLAR_ENABLED=$(yq_value "$config_file" '.polar.enabled' false)
  if [ "$POLAR_ENABLED" = true ]; then
    export POLAR_ACCESS_TOKEN=$(config_secret "$config_file" '.polar.access_token' POLAR_ACCESS_TOKEN)
    export POLAR_WEBHOOK_SECRET=$(config_secret "$config_file" '.polar.webhook_secret' POLAR_WEBHOOK_SECRET)
    export POLAR_PRO_MONTHLY_PRODUCT_ID=$(yq eval '.polar.pro_monthly_product_id // ""' "$config_file")
    export POLAR_PRO_ANNUAL_PRODUCT_ID=$(yq eval '.polar.pro_annual_product_id // ""' "$config_file")
    export POLAR_BUSINESS_MONTHLY_PRODUCT_ID=$(yq eval '.polar.business_monthly_product_id // ""' "$config_file")
    export POLAR_BUSINESS_ANNUAL_PRODUCT_ID=$(yq eval '.polar.business_annual_product_id // ""' "$config_file")
    export POLAR_SANDBOX=$(yq_value "$config_file" '.polar.sandbox' true)
  fi

  # Advanced options
  export ENABLE_KV_RATE_LIMITING=$(yq_value "$config_file" '.advanced.enable_kv_rate_limiting' false)
  export R2_BACKUP_BUCKET=$(yq eval '.advanced.r2_backup_bucket // ""' "$config_file")
  export R2_ASSETS_BUCKET_NAME=$(yq eval '.advanced.r2_assets_bucket_name // ""' "$config_file")
  export COLLISION_THRESHOLD=$(yq eval '.advanced.collision_threshold // ""' "$config_file")
  export DOCS_URL=$(yq eval '.advanced.docs_url // ""' "$config_file")

  # Cloudflare. If the config has no account_id, keep the one check_prerequisites read from wrangler.
  local account_id
  account_id=$(yq eval '.cloudflare.account_id // ""' "$config_file")
  if [ -n "$account_id" ]; then
    export CLOUDFLARE_ACCOUNT_ID="$account_id"
  fi

  # Custom domains for organizations (Cloudflare for SaaS, optional)
  export CF_ZONE_ID=$(yq eval '.cloudflare.zone_id // ""' "$config_file")
  if [ -n "$CF_ZONE_ID" ]; then
    export CF_SAAS_API_TOKEN=$(config_secret "$config_file" '.cloudflare.saas_api_token' CF_SAAS_API_TOKEN)
    if [ -z "$CF_SAAS_API_TOKEN" ]; then
      warning "cloudflare.zone_id is set, but CF_SAAS_API_TOKEN is empty. Custom domains for organizations stay off."
    fi
  else
    export CF_SAAS_API_TOKEN=""
  fi
}

load_config_basic() {
  local config_file="$1"

  # Basic grep-based parsing (limited functionality)
  export MAIN_DOMAIN=$(grep '^[[:space:]]*main:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "")
  export API_DOMAIN=$(grep '^[[:space:]]*api:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "")
  export REDIRECT_DOMAIN=$(grep '^[[:space:]]*redirect:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "")

  export GITHUB_CLIENT_ID=$(grep 'client_id:' "$config_file" | head -1 | awk '{print $2}' | tr -d '"' || echo "")
  export ENVIRONMENT_NAME=$(grep 'environment_name:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "production")
  export WORKER_NAME=$(grep 'worker_name:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "rushomon-production")
  export DOMAIN_TYPE=$(grep 'domain_type:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "custom")
  export SKIP_ROUTES=$(grep 'skip_routes:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "false")

  # R2 assets bucket (basic parsing)
  export R2_ASSETS_BUCKET_NAME=$(grep 'r2_assets_bucket_name:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "")

  # Cloudflare. If the config has no account_id, keep the one check_prerequisites read from wrangler.
  local account_id
  account_id=$(grep 'account_id:' "$config_file" | awk '{print $2}' | tr -d '"' || echo "")
  if [ -n "$account_id" ]; then
    export CLOUDFLARE_ACCOUNT_ID="$account_id"
  fi

  warning "Basic config parsing is limited - install yq for full support: brew install yq"
}

# Print a secret from the config, expanding a "${VAR}" reference.
# If the key is missing or empty, print the environment variable named var_name.
config_secret() {
  local config_file="$1"
  local path="$2"
  local var_name="$3"
  local value

  value=$(yq eval "$path // \"\"" "$config_file")
  if [ -n "$value" ]; then
    expand_env_var "$value"
  elif [ -n "${!var_name:-}" ]; then
    info "$var_name comes from the environment. The config doesn't set $path."
    echo "${!var_name}"
  fi
}

expand_env_var() {
  local value="$1"

  # Expand ${VAR} or $VAR syntax
  if [[ "$value" =~ ^\$\{([A-Z_]+)\}$ ]]; then
    local var_name="${BASH_REMATCH[1]}"
    echo "${!var_name:-}"
  elif [[ "$value" =~ ^\$([A-Z_]+)$ ]]; then
    local var_name="${BASH_REMATCH[1]}"
    echo "${!var_name:-}"
  else
    echo "$value"
  fi
}

save_config() {
  local config_file="$1"

  info "Saving configuration to $config_file"

  cat > "$config_file" <<EOF
# Rushomon Setup Configuration
# Generated on $(date)

cloudflare:
  account_id: "${CLOUDFLARE_ACCOUNT_ID:-}"

domains:
  strategy: "${DOMAIN_STRATEGY:-single}"
  main: "${MAIN_DOMAIN}"
  api: "${API_DOMAIN}"
  redirect: "${REDIRECT_DOMAIN}"

oauth:
  github:
    enabled: ${GITHUB_ENABLED:-true}
    client_id: "${GITHUB_CLIENT_ID}"
    client_secret: "\${GITHUB_CLIENT_SECRET}"

  google:
    enabled: ${GOOGLE_ENABLED:-false}
    client_id: "${GOOGLE_CLIENT_ID:-}"
    client_secret: "\${GOOGLE_CLIENT_SECRET}"

deployment:
  environment_name: "${ENVIRONMENT_NAME:-production}"
  worker_name: "${WORKER_NAME}"
  domain_type: "${DOMAIN_TYPE:-custom}"
  skip_routes: ${SKIP_ROUTES:-false}
  save_config: ${SAVE_CONFIG:-true}

secrets:
  jwt_secret: "\${JWT_SECRET}"

mailgun:
  enabled: $([ -n "${MAILGUN_DOMAIN:-}" ] && echo "true" || echo "false")
  domain: "${MAILGUN_DOMAIN:-}"
  base_url: "${MAILGUN_BASE_URL:-}"
  from: "${MAILGUN_FROM:-}"
  # Note: api_key should be set via MAILGUN_API_KEY environment variable

polar:
  enabled: ${POLAR_ENABLED:-false}
  access_token: "\${POLAR_ACCESS_TOKEN}"
  webhook_secret: "\${POLAR_WEBHOOK_SECRET}"
  pro_monthly_product_id: "${POLAR_PRO_MONTHLY_PRODUCT_ID:-}"
  pro_annual_product_id: "${POLAR_PRO_ANNUAL_PRODUCT_ID:-}"
  business_monthly_product_id: "${POLAR_BUSINESS_MONTHLY_PRODUCT_ID:-}"
  business_annual_product_id: "${POLAR_BUSINESS_ANNUAL_PRODUCT_ID:-}"

advanced:
  enable_kv_rate_limiting: ${ENABLE_KV_RATE_LIMITING:-false}
  r2_backup_bucket: "${R2_BACKUP_BUCKET:-}"
  r2_assets_bucket_name: "${R2_ASSETS_BUCKET_NAME:-}"
EOF

  success "Configuration saved to $config_file"
}

# Error handling
die() {
  error "$@"
  exit 1
}

# Check if command exists
require_command() {
  local cmd="$1"
  local install_msg="${2:-Install $cmd to continue}"

  if ! command -v "$cmd" &>/dev/null; then
    error "$cmd not found"
    info "$install_msg"
    exit 1
  fi
}
