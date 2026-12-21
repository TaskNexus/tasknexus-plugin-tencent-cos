from __future__ import annotations

from urllib.parse import quote

from django.db.models import Q
from django.http import StreamingHttpResponse
from rest_framework import status
from rest_framework.permissions import IsAuthenticated
from rest_framework.response import Response
from rest_framework.views import APIView

from plugin_system.sdk.services import get_service

from .cos_client import CosBucketClient, list_remote_buckets_for_account, test_account_connection
from .exceptions import TencentCosError
from .models import CosAccount, CosAuditLog, CosBucket, CosTransferJob
from .paths import join_relative_path, normalize_relative_path
from .serializers import (
    CosAccountSerializer,
    CosAuditLogSerializer,
    CosBucketSerializer,
    CosTransferJobSerializer,
)
from .services import (
    check_cos_permission,
    ensure_bucket_access,
    execute_file_center_import,
    get_project_by_id,
    get_user_accessible_project_ids,
    get_visible_accounts,
    get_visible_buckets,
    has_cos_permission,
    record_audit_log,
    resolve_bucket_by_id,
    trigger_bucket_cdn_refresh,
)
from .sts_service import issue_bucket_sts_credentials
from .tasks import run_file_center_import_job


def _error_response(error: TencentCosError) -> Response:
    return Response({"detail": error.message}, status=error.status_code)


def _get_account(account_id: int) -> CosAccount:
    account = CosAccount.objects.select_related("project").filter(id=account_id).first()
    if account is None:
        raise TencentCosError("腾讯云账号配置不存在。", 404)
    return account


def _ensure_account_permission(user, account: CosAccount, action: str) -> None:
    check_cos_permission(user, action, project=account.project)


class CosAccountListCreateView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request):
        try:
            project = get_project_by_id(request.query_params.get("project_id"))
        except TencentCosError as error:
            return _error_response(error)
        include_disabled = str(request.query_params.get("include_disabled") or "").lower() in {"1", "true"}
        accounts = get_visible_accounts(request.user, project=project, include_disabled=include_disabled)
        scope_filter = str(request.query_params.get("scope") or "").strip()
        if scope_filter == "global":
            accounts = accounts.filter(project__isnull=True)
        elif scope_filter == "project":
            accounts = accounts.filter(project__isnull=False)
        return Response(CosAccountSerializer(accounts, many=True).data)

    def post(self, request):
        try:
            project = get_project_by_id(request.data.get("project"))
        except TencentCosError as error:
            return _error_response(error)
        check_cos_permission(request.user, "tencent_cos.manage", project=project)
        serializer = CosAccountSerializer(data=request.data)
        serializer.is_valid(raise_exception=True)
        account = serializer.save(created_by=request.user)
        return Response(CosAccountSerializer(account).data, status=status.HTTP_201_CREATED)


class CosAccountDetailView(APIView):
    permission_classes = [IsAuthenticated]

    def patch(self, request, account_id: int):
        try:
            account = _get_account(account_id)
        except TencentCosError as error:
            return _error_response(error)
        _ensure_account_permission(request.user, account, "tencent_cos.manage")
        serializer = CosAccountSerializer(account, data=request.data, partial=True)
        serializer.is_valid(raise_exception=True)
        serializer.save()
        return Response(serializer.data)

    def delete(self, request, account_id: int):
        try:
            account = _get_account(account_id)
        except TencentCosError as error:
            return _error_response(error)
        _ensure_account_permission(request.user, account, "tencent_cos.manage")
        if account.buckets.exists():
            return Response(
                {"detail": "该腾讯云账号下仍有关联存储桶，请先解绑或删除关联存储桶。"},
                status=status.HTTP_409_CONFLICT,
            )
        account.delete()
        return Response(status=status.HTTP_204_NO_CONTENT)


class CosAccountTestView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, account_id: int):
        try:
            account = _get_account(account_id)
            _ensure_account_permission(request.user, account, "tencent_cos.manage")
            result = test_account_connection(account)
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosAccountRemoteBucketsView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request, account_id: int):
        try:
            account = _get_account(account_id)
            _ensure_account_permission(request.user, account, "tencent_cos.manage")
            buckets = list_remote_buckets_for_account(account)
        except TencentCosError as error:
            return _error_response(error)
        return Response({"buckets": buckets})


class CosBucketListCreateView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request):
        try:
            project = get_project_by_id(request.query_params.get("project_id"))
        except TencentCosError as error:
            return _error_response(error)
        include_disabled = str(request.query_params.get("include_disabled") or "").lower() in {"1", "true"}
        buckets = get_visible_buckets(request.user, project=project, include_disabled=include_disabled)
        scope_filter = str(request.query_params.get("scope") or "").strip()
        if scope_filter == "global":
            buckets = buckets.filter(project__isnull=True)
        elif scope_filter == "project":
            buckets = buckets.filter(project__isnull=False)
        return Response(CosBucketSerializer(buckets, many=True).data)

    def post(self, request):
        try:
            project = get_project_by_id(request.data.get("project"))
        except TencentCosError as error:
            return _error_response(error)
        check_cos_permission(request.user, "tencent_cos.manage", project=project)
        serializer = CosBucketSerializer(data=request.data)
        serializer.is_valid(raise_exception=True)
        bucket = serializer.save(created_by=request.user)
        return Response(CosBucketSerializer(bucket).data, status=status.HTTP_201_CREATED)


class CosBucketDetailView(APIView):
    permission_classes = [IsAuthenticated]

    def patch(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.manage")
        except TencentCosError as error:
            return _error_response(error)
        serializer = CosBucketSerializer(bucket, data=request.data, partial=True)
        serializer.is_valid(raise_exception=True)
        serializer.save()
        return Response(serializer.data)

    def delete(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.manage")
        except TencentCosError as error:
            return _error_response(error)
        bucket.delete()
        return Response(status=status.HTTP_204_NO_CONTENT)


class CosBucketTestView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.view")
            result = CosBucketClient(bucket).test_connection()
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosBucketCorsView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.view")
            origin = str(request.query_params.get("origin") or request.headers.get("Origin") or "")
            result = CosBucketClient(bucket).inspect_cors(expected_origin=origin)
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)

    def put(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.manage")
            raw_origins = request.data.get("allowed_origins")
            allowed_origins = list(raw_origins) if isinstance(raw_origins, list) else ["*"]
            result = CosBucketClient(bucket).configure_cors(allowed_origins=allowed_origins)
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.CORS_UPDATE,
                extra_json={"allowed_origins": allowed_origins},
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosObjectsView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.view")
            listing = CosBucketClient(bucket).list_objects(
                str(request.query_params.get("path") or ""),
                search=str(request.query_params.get("search") or ""),
                continuation_token=str(request.query_params.get("continuation_token") or ""),
                max_keys=int(request.query_params.get("max_keys") or 100),
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response({"bucket": CosBucketSerializer(bucket).data, **listing})

    def delete(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.delete")
            if not bucket.allow_delete:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放删除权限。", 403)
            paths = request.data.get("paths")
            if not isinstance(paths, list):
                single_path = str(request.query_params.get("path") or request.data.get("path") or "").strip()
                paths = [single_path] if single_path else []
            if not paths:
                raise TencentCosError("请指定至少一个待删除的对象路径。", 400)
            recursive = bool(request.data.get("recursive", False))
            result = CosBucketClient(bucket).delete_objects(paths, recursive_dir=recursive)
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.DELETE,
                object_key=",".join(str(p) for p in paths)[:1024],
                extra_json={"deleted_count": result["deleted_count"], "recursive": recursive},
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosObjectMetaView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.view")
            path = str(request.query_params.get("path") or "")
            result = CosBucketClient(bucket).head_object(path)
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)

    def patch(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.write")
            if not bucket.allow_write:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
            path = str(request.data.get("path") or "")
            result = CosBucketClient(bucket).update_object_metadata(
                path,
                content_type=request.data.get("content_type"),
                cache_control=request.data.get("cache_control"),
                content_disposition=request.data.get("content_disposition"),
                content_encoding=request.data.get("content_encoding"),
                storage_class=request.data.get("storage_class"),
                acl=request.data.get("acl"),
                metadata=request.data.get("metadata"),
            )
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.META_UPDATE,
                object_key=result["path"],
                extra_json={"acl": result["acl"], "storage_class": result["storage_class"]},
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosObjectVersionsView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.view")
            path = str(request.query_params.get("path") or "")
            versions = CosBucketClient(bucket).list_object_versions(path)
        except TencentCosError as error:
            return _error_response(error)
        return Response({"path": path, "versions": versions})


class CosObjectMkdirView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.write")
            if not bucket.allow_write:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
            path = str(request.data.get("path") or "")
            result = CosBucketClient(bucket).mkdir(path)
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.MKDIR,
                object_key=result["path"],
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result, status=status.HTTP_201_CREATED)


class CosObjectCopyMoveView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.write")
            if not bucket.allow_write:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
            source_path = str(request.data.get("source_path") or "")
            target_path = str(request.data.get("target_path") or "")
            move = bool(request.data.get("move", False))
            if move and not bucket.allow_delete:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放删除权限，无法移动对象。", 403)
            result = CosBucketClient(bucket).copy_object(source_path, target_path, move=move)
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.MOVE if move else CosAuditLog.Actions.COPY,
                object_key=result["source_path"],
                target_key=result["target_path"],
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosObjectContentView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.view")
            path = str(request.query_params.get("path") or "")
            client = CosBucketClient(bucket)
            content = client.read_text(path)
            urls = client.build_urls(path)
        except TencentCosError as error:
            return _error_response(error)
        return Response({"path": path, "content": content, **urls})

    def put(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.write")
            if not bucket.allow_write:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
            path = str(request.data.get("path") or "")
            content = str(request.data.get("content") or "")
            content_type = str(request.data.get("content_type") or "")
            result = CosBucketClient(bucket).write_text(path, content, content_type=content_type)
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.EDIT,
                object_key=result["path"],
                size_bytes=result["size_bytes"],
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosObjectUploadView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.write")
            if not bucket.allow_write:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
            uploaded = request.FILES.get("file")
            if uploaded is None:
                raise TencentCosError("请选择需要上传的文件。", 400)
            target_dir = str(request.data.get("path") or "")
            relative_name = str(request.data.get("relative_path") or uploaded.name or "")
            target_path = join_relative_path(target_dir, relative_name)
            acl = str(request.data.get("acl") or "")
            storage_class = str(request.data.get("storage_class") or "")
            cache_control = str(request.data.get("cache_control") or "")
            content_type = str(request.data.get("content_type") or "")
            auto_purge_cdn = str(request.data.get("auto_purge_cdn") or "").lower() in {"1", "true"}

            result = CosBucketClient(bucket).put_stream(
                target_path,
                uploaded.file,
                size_bytes=uploaded.size,
                content_type=content_type,
                cache_control=cache_control,
                acl=acl,
                storage_class=storage_class,
            )
            cdn_task_id = ""
            if auto_purge_cdn and bucket.cdn_domain and bucket.cdn_refresh_enabled:
                ensure_bucket_access(request.user, bucket, "tencent_cos.cdn_refresh")
                cdn_resp = trigger_bucket_cdn_refresh(
                    bucket,
                    mode="url",
                    targets=[result["path"]],
                    operator=request.user,
                )
                cdn_task_id = cdn_resp["task_id"]
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.UPLOAD,
                object_key=result["path"],
                size_bytes=uploaded.size,
                extra_json={"mode": "server_proxy", "cdn_task_id": cdn_task_id},
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response({**result, "cdn_task_id": cdn_task_id}, status=status.HTTP_201_CREATED)


class CosObjectDownloadView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.view")
            path = str(request.query_params.get("path") or "")
            stream = CosBucketClient(bucket).download_stream(path)
        except TencentCosError as error:
            return _error_response(error)
        response = StreamingHttpResponse(stream.chunks, content_type=stream.content_type)
        if stream.content_length is not None:
            response["Content-Length"] = str(stream.content_length)
        encoded_name = quote(stream.file_name, safe="")
        response["Content-Disposition"] = f"attachment; filename*=UTF-8''{encoded_name}"
        return response


class CosObjectPresignView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            method = str(request.data.get("method") or "GET").strip().upper()
            required_action = "tencent_cos.write" if method == "PUT" else "tencent_cos.view"
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action=required_action)
            path = str(request.data.get("path") or "")
            expires_seconds = int(request.data.get("expires_seconds") or 3600)
            download_filename = str(request.data.get("download_filename") or "")
            result = CosBucketClient(bucket).get_presigned_url(
                path,
                method=method,
                expires_seconds=expires_seconds,
                download_filename=download_filename,
            )
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.PRESIGN,
                object_key=result["path"],
                extra_json={"method": method, "expires_seconds": expires_seconds},
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosStsCredentialsView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            raw_actions = request.data.get("actions") or ["upload"]
            actions = [str(item).strip().lower() for item in raw_actions] if isinstance(raw_actions, list) else ["upload"]
            required_permission = "tencent_cos.view"
            if "delete" in actions:
                required_permission = "tencent_cos.delete"
            elif "upload" in actions:
                required_permission = "tencent_cos.write"
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action=required_permission)
            if "upload" in actions and not bucket.allow_write:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
            if "delete" in actions and not bucket.allow_delete:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放删除权限。", 403)
            prefix = str(request.data.get("prefix") or "")
            duration_seconds = int(request.data.get("duration_seconds") or 900)
            result = issue_bucket_sts_credentials(
                bucket,
                prefix=prefix,
                actions=actions,
                duration_seconds=duration_seconds,
            )
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.STS_ISSUE,
                source_channel=CosAuditLog.SourceChannels.STS,
                object_key=result["allow_prefix"],
                extra_json={"actions": actions, "duration_seconds": result["duration_seconds"]},
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosUploadCompleteView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.write")
            path = normalize_relative_path(str(request.data.get("path") or ""), allow_root=False)
            size_bytes = int(request.data.get("size_bytes") or 0)
            etag = str(request.data.get("etag") or "").strip('"')
            auto_purge_cdn = bool(request.data.get("auto_purge_cdn", False))
            urls = CosBucketClient(bucket).build_urls(path)
            cdn_task_id = ""
            if auto_purge_cdn and bucket.cdn_domain and bucket.cdn_refresh_enabled:
                ensure_bucket_access(request.user, bucket, "tencent_cos.cdn_refresh")
                cdn_resp = trigger_bucket_cdn_refresh(
                    bucket,
                    mode="url",
                    targets=[path],
                    operator=request.user,
                )
                cdn_task_id = cdn_resp["task_id"]
            record_audit_log(
                bucket=bucket,
                operator=request.user,
                action=CosAuditLog.Actions.UPLOAD,
                object_key=path,
                size_bytes=size_bytes,
                extra_json={"mode": "sts_direct", "etag": etag, "cdn_task_id": cdn_task_id},
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response({"path": path, "etag": etag, "size_bytes": size_bytes, "cdn_task_id": cdn_task_id, **urls})


class CosCdnRefreshView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.cdn_refresh")
            mode = str(request.data.get("mode") or "url")
            raw_targets = request.data.get("targets") or []
            if isinstance(raw_targets, str):
                targets = [item.strip() for item in raw_targets.splitlines() if item.strip()]
            elif isinstance(raw_targets, list):
                targets = [str(item).strip() for item in raw_targets if str(item).strip()]
            else:
                targets = []
            flush_type = str(request.data.get("flush_type") or "flush")
            result = trigger_bucket_cdn_refresh(
                bucket,
                mode=mode,
                targets=targets,
                flush_type=flush_type,
                operator=request.user,
            )
        except TencentCosError as error:
            return _error_response(error)
        return Response(result)


class CosImportFromFileCenterView(APIView):
    permission_classes = [IsAuthenticated]

    def post(self, request, bucket_id: int):
        try:
            bucket = resolve_bucket_by_id(bucket_id, user=request.user, action="tencent_cos.write")
            if not bucket.allow_write:
                raise TencentCosError(f"存储桶「{bucket.name}」未开放写入权限。", 403)
            source_slug = str(request.data.get("source_slug") or "")
            source_path = str(request.data.get("source_path") or "")
            target_prefix = str(request.data.get("target_prefix") or "")
            target_key = str(request.data.get("target_key") or "")
            acl = str(request.data.get("acl") or "")
            storage_class = str(request.data.get("storage_class") or "")
            cache_control = str(request.data.get("cache_control") or "")
            auto_purge_cdn = bool(request.data.get("auto_purge_cdn", False))
            run_async = bool(request.data.get("async", False))
            if auto_purge_cdn and bucket.cdn_domain and bucket.cdn_refresh_enabled:
                ensure_bucket_access(request.user, bucket, "tencent_cos.cdn_refresh")

            job = CosTransferJob.objects.create(
                project=bucket.project,
                bucket=bucket,
                job_type=CosTransferJob.JobTypes.FILE_CENTER_IMPORT,
                status=CosTransferJob.Statuses.PENDING,
                params_json={
                    "source_slug": source_slug,
                    "source_path": source_path,
                    "target_prefix": target_prefix,
                    "target_key": target_key,
                    "acl": acl,
                    "storage_class": storage_class,
                    "cache_control": cache_control,
                    "auto_purge_cdn": auto_purge_cdn,
                },
                created_by=request.user,
            )
            if run_async:
                run_file_center_import_job.delay(job.id)
                return Response(CosTransferJobSerializer(job).data, status=status.HTTP_202_ACCEPTED)

            execute_file_center_import(
                bucket,
                source_slug=source_slug,
                source_path=source_path,
                target_prefix=target_prefix,
                target_key=target_key,
                acl=acl,
                storage_class=storage_class,
                cache_control=cache_control,
                auto_purge_cdn=auto_purge_cdn,
                operator=request.user,
                job=job,
            )
            job.refresh_from_db()
        except TencentCosError as error:
            return _error_response(error)
        return Response(CosTransferJobSerializer(job).data, status=status.HTTP_201_CREATED)


class CosFileCenterSourcesView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request):
        service = get_service("file_center.storage")
        if service is None:
            return Response({"available": False, "sources": []})
        return Response({"available": True, "sources": service.list_sources()})


class CosTransferJobListView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request):
        queryset = CosTransferJob.objects.select_related("bucket", "created_by")
        bucket_id = request.query_params.get("bucket_id")
        if bucket_id:
            queryset = queryset.filter(bucket_id=int(bucket_id))
        if not has_cos_permission(request.user, "tencent_cos.manage"):
            project_ids = get_user_accessible_project_ids(request.user)
            queryset = queryset.filter(Q(project__isnull=True) | Q(project_id__in=project_ids))
        return Response(CosTransferJobSerializer(queryset[:100], many=True).data)


class CosTransferJobDetailView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request, job_id: int):
        job = CosTransferJob.objects.select_related("bucket", "project", "created_by").filter(id=job_id).first()
        if job is None:
            return Response({"detail": "传输任务不存在。"}, status=status.HTTP_404_NOT_FOUND)
        if job.project is not None:
            check_cos_permission(request.user, "tencent_cos.view", project=job.project)
        else:
            check_cos_permission(request.user, "tencent_cos.view")
        return Response(CosTransferJobSerializer(job).data)


class CosAuditLogListView(APIView):
    permission_classes = [IsAuthenticated]

    def get(self, request):
        queryset = CosAuditLog.objects.select_related("bucket", "operator", "project")
        bucket_id = request.query_params.get("bucket_id")
        if bucket_id:
            try:
                bucket = resolve_bucket_by_id(int(bucket_id), user=request.user, action="tencent_cos.view")
            except TencentCosError as error:
                return _error_response(error)
            queryset = queryset.filter(bucket=bucket)
        else:
            if not has_cos_permission(request.user, "tencent_cos.manage"):
                project_ids = get_user_accessible_project_ids(request.user)
                queryset = queryset.filter(Q(project__isnull=True) | Q(project_id__in=project_ids))
        action_filter = str(request.query_params.get("action") or "").strip()
        if action_filter:
            queryset = queryset.filter(action=action_filter)
        return Response(CosAuditLogSerializer(queryset[:200], many=True).data)
