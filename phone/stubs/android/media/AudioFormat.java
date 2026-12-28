package android.media;
public final class AudioFormat {
    public static final int ENCODING_PCM_16BIT = 2, CHANNEL_OUT_MONO = 4, CHANNEL_IN_MONO = 16;
    public static class Builder {
        public Builder setEncoding(int encoding) { return this; }
        public Builder setSampleRate(int rate) { return this; }
        public Builder setChannelMask(int mask) { return this; }
        public AudioFormat build() { throw new RuntimeException(); }
    }
}
