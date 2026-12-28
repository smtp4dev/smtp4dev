package org.languagetool.tokenizers.de;

import java.io.IOException;
import java.util.Collections;
import java.util.List;

import org.languagetool.tokenizers.Tokenizer;

public class GermanCompoundTokenizer implements Tokenizer {
  private final boolean strictMode;
  private final int minimumWordLength;

  public GermanCompoundTokenizer() throws IOException {
    this(true);
  }

  public GermanCompoundTokenizer(boolean strictMode) throws IOException {
    this.strictMode = strictMode;
    this.minimumWordLength = 3;
  }

  @Override
  public List<String> tokenize(String word) {
    if (word == null || word.length() == 0) {
      return Collections.singletonList(word);
    }
    return Collections.singletonList(word);
  }
}
