/// Org member exclusion handlers (JIT provisioning tombstones)
///
/// GET    /api/orgs/{id}/member-exclusions            - List blocked members
/// DELETE /api/orgs/{id}/member-exclusions/{user_id}  - Lift a block
use crate::auth;
use crate::services::OrgService;
use crate::utils::AppError;
use worker::d1::D1Database;
use worker::{Request, Response, Result, RouteContext};

#[utoipa::path(
    get,
    path = "/api/orgs/{id}/member-exclusions",
    tag = "Organizations",
    summary = "List member exclusions",
    description = "Lists users blocked from automatic domain-based re-joining after removal. Owners and admins only",
    params(
        ("id" = String, Path, description = "Organization ID"),
    ),
    responses(
        (status = 200, description = "List of member exclusions"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Insufficient role"),
        (status = 404, description = "Organization not found"),
    ),
    security(("Bearer" = []), ("session_cookie" = []))
)]
pub async fn handle_list_member_exclusions(
    req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    Ok(inner_list_member_exclusions(req, ctx)
        .await
        .unwrap_or_else(crate::utils::errors::AppError::into_response))
}

async fn inner_list_member_exclusions(
    req: Request,
    ctx: RouteContext<()>,
) -> Result<Response, AppError> {
    let user_ctx = auth::authenticate_request(&req, &ctx).await?;

    let org_id = ctx
        .param("id")
        .ok_or_else(|| AppError::BadRequest("Missing org id".to_string()))?
        .clone();

    let db = ctx.env.get_binding::<D1Database>("rushomon")?;
    let exclusions = OrgService::new()
        .list_exclusions(&db, &org_id, &user_ctx.user_id)
        .await?;

    Ok(Response::from_json(
        &serde_json::json!({ "exclusions": exclusions }),
    )?)
}

#[utoipa::path(
    delete,
    path = "/api/orgs/{id}/member-exclusions/{user_id}",
    tag = "Organizations",
    summary = "Remove a member exclusion",
    description = "Lifts the automatic re-join block for a previously removed member, allowing domain-based JIT provisioning to apply again on their next sign-in. Owners and admins only",
    params(
        ("id" = String, Path, description = "Organization ID"),
        ("user_id" = String, Path, description = "User ID to unblock"),
    ),
    responses(
        (status = 200, description = "Exclusion removed"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Insufficient role"),
        (status = 404, description = "Organization not found"),
    ),
    security(("Bearer" = []), ("session_cookie" = []))
)]
pub async fn handle_delete_member_exclusion(
    req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    Ok(inner_delete_member_exclusion(req, ctx)
        .await
        .unwrap_or_else(crate::utils::errors::AppError::into_response))
}

async fn inner_delete_member_exclusion(
    req: Request,
    ctx: RouteContext<()>,
) -> Result<Response, AppError> {
    let user_ctx = auth::authenticate_request(&req, &ctx).await?;

    let org_id = ctx
        .param("id")
        .ok_or_else(|| AppError::BadRequest("Missing org id".to_string()))?
        .clone();
    let target_user_id = ctx
        .param("user_id")
        .ok_or_else(|| AppError::BadRequest("Missing user_id".to_string()))?
        .clone();

    let db = ctx.env.get_binding::<D1Database>("rushomon")?;
    OrgService::new()
        .remove_exclusion(&db, &org_id, &user_ctx.user_id, &target_user_id)
        .await?;

    Ok(Response::from_json(
        &serde_json::json!({ "message": "Exclusion removed" }),
    )?)
}
