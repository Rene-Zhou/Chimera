#pragma once
#include <stdint.h>
#include <stddef.h>

// 私有值类型。number 只在资源请求、布局序号和系统事件参数中使用，绝不进入网页。
typedef struct {
    uint64_t generation, instance, document, load, number;
} ReaderKey;

// Swift 同步独占已初始化的 capacity 字节。输入占前 len 字节。返回输出长度、
// -1（失败）或 -2（需继续等待）。仅 receive 可达 12 MiB，其余最多 64 KiB。
int32_t chimera_reader_event(ReaderKey key, uint32_t op, uint8_t *buffer, size_t len, size_t capacity);
