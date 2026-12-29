#include <stdint.h>

int32_t stellar_present_replay(void *layer, double (*receive_event)(uintptr_t),
                               double (*now)(void), double (*wait_presented)(void));
