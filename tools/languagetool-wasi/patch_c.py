from pathlib import Path
import os
c=Path(os.environ['TEMP'])/'lt45wasi'/'target/c'
f=c/'fiber.c'; s=f.read_text(encoding='utf-8')
s=s.replace('#if TEAVM_UNIX\n    #include <signal.h>','#if 0\n    #include <signal.h>',1)
s=s.replace('#if TEAVM_UNIX && !TEAVM_APPLE && !defined(__EMSCRIPTEN__)','#if 0',1)
s=s.replace('#elif !defined(__EMSCRIPTEN__)','#elif 0',1)
s=s.replace('#ifdef __EMSCRIPTEN__','#if 1',1)
f.write_text(s,encoding='utf-8')
f=c/'memory.c'; s=f.read_text(encoding='utf-8')
s=s.replace('    #include <unistd.h>\n    #include <sys/mman.h>\n','')
s=s.replace('#if defined(__EMSCRIPTEN__)','#if 1',1)
s=s.replace('        mprotect(address, size, PROT_NONE);\n','        (void) address; (void) size;\n',1)
f.write_text(s,encoding='utf-8')
f=c/'file.c'; s=f.read_text(encoding='utf-8')
s=s.replace('#include <pwd.h>\n','')
old='''int32_t teavm_file_homeDirectory(char16_t** result) {
    struct passwd *pw = getpwuid(getuid());
    int32_t length;
    *result = teavm_mbToChar16(pw->pw_dir, &length);
    return length;
}'''
new='''int32_t teavm_file_homeDirectory(char16_t** result) {
    static const char16_t string[] = u"/";
    char16_t* copy = malloc(sizeof(string));
    *result = copy;
    int32_t i = 0;
    while (string[i] != 0) { copy[i] = string[i]; i++; }
    return i;
}'''
if old in s: s=s.replace(old,new,1)
f.write_text(s,encoding='utf-8')
