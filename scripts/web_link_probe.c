/* Links libreplicant_client_web.a into a Wasm module, as a browser host does. CI checks the module
   imports no file system calls, then runs it to check SQLite was built for threads. */
#include <stdio.h>
#include "replicant.h"

int sqlite3_threadsafe(void);

int main(int argc, char** argv) {
    (void)argv;
    if (argc > 1) {
        struct ReplicantConfig config = {0};
        config.struct_size = sizeof config;
        struct Replicant* handle = NULL;
        if (replicant_create(&config, &handle) == ReplicantSyncResult_Success) {
            char id[REPLICANT_DOCUMENT_ID_LEN + 1];
            replicant_create_document(handle, "{}", id);
            uint8_t* bytes = NULL;
            size_t length = 0;
            replicant_store_snapshot(handle, &bytes, &length);
            replicant_bytes_free(bytes, length);
            replicant_destroy(handle);
        }
        replicant_set_credentials("/", "", "", "", "");
    }
    printf("abi %u threadsafe %d\n", (unsigned)replicant_abi_version(), sqlite3_threadsafe());
    return 0;
}
