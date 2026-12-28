package org.languagetool.tokenizers;

import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import org.languagetool.Language;

public class SRXSentenceTokenizer implements SentenceTokenizer {
  private final Language language;
  private boolean singleLineBreaksMarksParagraph;

  public SRXSentenceTokenizer(Language language) {
    this.language = Objects.requireNonNull(language);
  }

  public SRXSentenceTokenizer(Language language, String srxInClassPath) {
    this(language);
  }

  @Override
  public final List<String> tokenize(String text) {
    List<String> sentences = new ArrayList<>();
    if (text == null || text.length() == 0) return sentences;
    int n = text.length();
    int start = 0;
    int i = 0;
    while (i < n) {
      char c = text.charAt(i);
      if (c == '.' || c == '!' || c == '?' || c == '\u2026') {
        int j = i + 1;
        while (j < n) {
          char q = text.charAt(j);
          if (q == '"' || q == '\'' || q == ')' || q == ']' || q == '\u201d' || q == '\u00bb' || q == '\u2019') {
            j++;
          } else {
            break;
          }
        }
        boolean boundary = j >= n || Character.isWhitespace(text.charAt(j));
        if (boundary && c == '.') {
          if (i > 0 && i + 1 < n && Character.isDigit(text.charAt(i - 1)) && Character.isDigit(text.charAt(i + 1))) {
            boundary = false;
          }
          if (boundary && isAbbreviation(text, start, i)) {
            boundary = false;
          }
        }
        if (boundary) {
          while (j < n && Character.isWhitespace(text.charAt(j))) j++;
          sentences.add(text.substring(start, j));
          start = j;
          i = j;
          continue;
        }
      }
      i++;
    }
    if (start < n) sentences.add(text.substring(start));
    return sentences;
  }

  private static boolean isAbbreviation(String text, int sentenceStart, int dotIndex) {
    int w = dotIndex - 1;
    while (w >= sentenceStart && Character.isLetter(text.charAt(w))) w--;
    int len = dotIndex - w - 1;
    if (len == 0) return false;
    if (len == 1) return true;
    String word = text.substring(w + 1, dotIndex).toLowerCase();
    String[] abbrevs = {"mr","mrs","ms","dr","prof","sr","jr","st","vs","etc","e.g","i.e","fig","no","inc","ltd","co","corp","dept","approx","cf","vol","p","pp","ch","sec","gen","col","maj","capt","rev","hon","gov","sen","rep","pres","jan","feb","mar","apr","jun","jul","aug","sep","sept","oct","nov","dec"};
    for (String a : abbrevs) if (a.equals(word)) return true;
    return false;
  }

  @Override
  public final boolean singleLineBreaksMarksPara() {
    return singleLineBreaksMarksParagraph;
  }

  @Override
  public final void setSingleLineBreaksMarksParagraph(boolean lineBreakParagraphs) {
    singleLineBreaksMarksParagraph = lineBreakParagraphs;
  }
}
