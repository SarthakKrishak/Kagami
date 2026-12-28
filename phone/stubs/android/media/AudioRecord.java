package android.media;
public class AudioRecord {
    public static final int RECORDSTATE_RECORDING = 3;
    public void startRecording() { }
    public int getRecordingState() { throw new RuntimeException(); }
    public int read(byte[] into, int offset, int size) { throw new RuntimeException(); }
    public void stop() { }
    public void release() { }
}
