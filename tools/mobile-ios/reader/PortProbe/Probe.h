#include "../../../../app/src-tauri/ios/ReaderPort/ReaderPort.h"

// 仅在双 feature + Debug + iOS Simulator 中，缓冲区约定与 ReaderPort 相同。
int32_t chimera_reader_port_probe(uint32_t op, uint8_t *buffer, size_t len, size_t capacity);
