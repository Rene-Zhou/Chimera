#include <stdint.h>
#include <stddef.h>

// 全部字段按值传递。buffer 必须是本次调用独占的已初始化内存，不超过 64 KiB。
// 前 len 字节为 UTF-8 控制消息。返回 0 表示成功或 EOF，正数为输出长度，
// -2 表示需要在后台再等一次就绪，其余负数均中止。正文只从 Read 返回。
typedef struct {
    uint64_t instance, doc, load, number;
} ProbeKey;

int32_t chimera_ios_probe(ProbeKey key, uint8_t *buffer, size_t len, size_t capacity);
