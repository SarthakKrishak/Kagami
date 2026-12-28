package android.graphics;
public final class Bitmap {
    public enum Config { ALPHA_8, RGB_565, ARGB_4444, ARGB_8888 }
    public enum CompressFormat { JPEG, PNG }
    public static Bitmap createBitmap(int width, int height, Config config) { throw new RuntimeException(); }
    public boolean compress(CompressFormat format, int quality, java.io.OutputStream to) { throw new RuntimeException(); }
}
