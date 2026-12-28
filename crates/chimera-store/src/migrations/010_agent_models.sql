-- 旧服务保留原 model 和 revision，没有附表记录时按单模型读取。
CREATE TABLE IF NOT EXISTS ai_provider_models (
    provider TEXT PRIMARY KEY NOT NULL REFERENCES ai_providers(id) ON DELETE CASCADE,
    models TEXT NOT NULL CHECK(json_valid(models) AND json_type(models) = 'array'
                               AND json_array_length(models) <= 256)
) STRICT;
