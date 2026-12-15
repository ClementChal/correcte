#include <windows.h>
#include <cstdio>
#include <cstring>

int main() {
    SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    const auto library = LoadLibraryW(L"ggml-base.dll");
    if (!library) return 1;
    using OpenFile = FILE * (*)(const char *, const char *);
    const auto open_file = reinterpret_cast<OpenFile>(GetProcAddress(library, "ggml_fopen"));
    if (!open_file) return 2;

    const char expected[] = "shared CRT stream";
    auto file = std::fopen("crt-stream.bin", "wb");
    if (!file) return 3;
    const auto written = std::fwrite(expected, 1, sizeof(expected), file);
    const auto closed = std::fclose(file);
    if (written != sizeof(expected) || closed != 0) return 4;

    // Mirror llama_file: ggml-base opens the stream, another module seeks and reads it.
    file = open_file("crt-stream.bin", "rb");
    if (!file) return 5;
    if (_fseeki64(file, 0, SEEK_END) || _ftelli64(file) != sizeof(expected) ||
        _fseeki64(file, 0, SEEK_SET)) return 6;
    char actual[sizeof(expected)] = {};
    const auto count = std::fread(actual, 1, sizeof(actual), file);
    const auto result = std::fclose(file);
    if (count != sizeof(actual) || result || std::memcmp(actual, expected, sizeof(actual))) return 7;
    FreeLibrary(library);
    return 0;
}
