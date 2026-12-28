package org.teavm.classlib.java.text;

public final class TNormalizer {
    public enum Form { NFC, NFD, NFKC, NFKD }

    private TNormalizer() {}

    public static String normalize(CharSequence src, Form form) {
        if (src == null) throw new NullPointerException("src");
        if (form == null) throw new NullPointerException("form");
        StringBuilder sb = new StringBuilder(src.length() + 8);
        for (int i = 0; i < src.length(); i++) {
            char c = src.charAt(i);
            char base = baseOf(c);
            if (form == Form.NFD || form == Form.NFKD) {
                if (base != c) {
                    sb.append(base);
                    sb.append(combiningMarkOf(c));
                } else {
                    sb.append(c);
                }
            } else {
                // Composition is the identity for the Latin subset we support.
                if (c >= '\u0300' && c <= '\u036f') {
                    // drop combining marks when composing
                } else {
                    sb.append(c);
                }
            }
        }
        return sb.toString();
    }

    public static boolean isNormalized(CharSequence src, Form form) {
        return normalize(src, form).equals(src.toString());
    }

    private static char baseOf(char c) {
        switch (c) {
            case '\u00e1': case '\u00e0': case '\u00e2': case '\u00e4': case '\u00e3': case '\u00e5': return 'a';
            case '\u00c1': case '\u00c0': case '\u00c2': case '\u00c4': case '\u00c3': case '\u00c5': return 'A';
            case '\u00e9': case '\u00e8': case '\u00ea': case '\u00eb': return 'e';
            case '\u00c9': case '\u00c8': case '\u00ca': case '\u00cb': return 'E';
            case '\u00ed': case '\u00ec': case '\u00ee': case '\u00ef': return 'i';
            case '\u00cd': case '\u00cc': case '\u00ce': case '\u00cf': return 'I';
            case '\u00f3': case '\u00f2': case '\u00f4': case '\u00f6': case '\u00f5': return 'o';
            case '\u00d3': case '\u00d2': case '\u00d4': case '\u00d6': case '\u00d5': return 'O';
            case '\u00fa': case '\u00f9': case '\u00fb': case '\u00fc': return 'u';
            case '\u00da': case '\u00d9': case '\u00db': case '\u00dc': return 'U';
            case '\u00f1': return 'n';
            case '\u00d1': return 'N';
            case '\u00e7': return 'c';
            case '\u00c7': return 'C';
            case '\u00fd': case '\u00ff': return 'y';
            case '\u00dd': return 'Y';
            default: return c;
        }
    }

    private static char combiningMarkOf(char c) {
        switch (c) {
            case '\u00e1': case '\u00c1': case '\u00e9': case '\u00c9': case '\u00ed': case '\u00cd':
            case '\u00f3': case '\u00d3': case '\u00fa': case '\u00da': return '\u0301';
            case '\u00e0': case '\u00c0': case '\u00e8': case '\u00c8': case '\u00ec': case '\u00cc':
            case '\u00f2': case '\u00d2': case '\u00f9': case '\u00d9': return '\u0300';
            case '\u00e2': case '\u00c2': case '\u00ea': case '\u00ca': case '\u00ee': case '\u00ce':
            case '\u00f4': case '\u00d4': case '\u00fb': case '\u00db': return '\u0302';
            case '\u00e4': case '\u00c4': case '\u00eb': case '\u00cb': case '\u00ef': case '\u00cf':
            case '\u00f6': case '\u00d6': case '\u00fc': case '\u00dc': return '\u0308';
            case '\u00e3': case '\u00c3': case '\u00f5': case '\u00d5': case '\u00f1': case '\u00d1': return '\u0303';
            case '\u00e5': case '\u00c5': return '\u030a';
            case '\u00e7': case '\u00c7': return '\u0327';
            default: return '\u0301';
        }
    }
}
