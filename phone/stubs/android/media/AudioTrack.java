package android.media;
public class AudioTrack {
    public static final int WRITE_NON_BLOCKING = 1;
    public void play() { }
    public void pause() { }
    public int write(byte[] from, int offset, int size, int mode) { throw new RuntimeException(); }
    public void release() { }
}
