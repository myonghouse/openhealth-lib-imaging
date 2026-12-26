#pragma once
#include <stddef.h>
#include <stdint.h>

typedef struct OHImaging OHImaging;
OHImaging *oh_imaging_new(void);
void oh_imaging_free(OHImaging *handle);
// Serialize calls and borrow inputs for the duration of the call. Release errors with
// oh_imaging_error_free and binary results with oh_buffer_free using the original length.
uint8_t *oh_imaging_execute(OHImaging *handle, const char *command, const uint8_t *bytes,
                            size_t len, size_t *out_len, char **error);
void oh_buffer_free(uint8_t *result, size_t len);
void oh_imaging_error_free(char *error);
