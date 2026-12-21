from django.db import migrations, models


class Migration(migrations.Migration):
    dependencies = [
        ("tencent_cos", "0001_initial"),
    ]

    operations = [
        migrations.AlterField(
            model_name="cosbucket",
            name="default_storage_class",
            field=models.CharField(
                blank=True,
                choices=[
                    ("", "继承存储桶默认（自动适配单/多AZ）"),
                    ("STANDARD", "标准存储"),
                    ("MAZ_STANDARD", "标准存储（多AZ）"),
                    ("STANDARD_IA", "低频存储"),
                    ("MAZ_STANDARD_IA", "低频存储（多AZ）"),
                    ("ARCHIVE", "归档存储"),
                    ("INTELLIGENT_TIERING", "智能分层存储"),
                    ("MAZ_INTELLIGENT_TIERING", "智能分层存储（多AZ）"),
                ],
                default="",
                max_length=32,
            ),
        ),
    ]
