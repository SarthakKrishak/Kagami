package android.content.pm;
public abstract class PackageManager {
    public abstract ApplicationInfo getApplicationInfo(String name, int flags) throws Exception;
    public abstract CharSequence getApplicationLabel(ApplicationInfo app);
    public abstract android.graphics.drawable.Drawable getApplicationIcon(ApplicationInfo app);
}
