from django.apps import AppConfig


class TencentCosConfig(AppConfig):
    default_auto_field = "django.db.models.BigAutoField"
    name = "tasknexus_tencent_cos"
    label = "tencent_cos"
    verbose_name = "腾讯云 COS"
