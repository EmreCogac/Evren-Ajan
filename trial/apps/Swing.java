import javax.swing.*;

public class Swing {
    public static void main(String[] args) {
        SwingUtilities.invokeLater(() -> {
            JFrame f = new JFrame("Deneme Java");
            JPanel p = new JPanel();
            p.setLayout(new BoxLayout(p, BoxLayout.Y_AXIS));
            JTextField name = new JTextField(20);
            name.getAccessibleContext().setAccessibleName("Ad");
            JPasswordField secret = new JPasswordField("GizliParola123", 20);
            secret.getAccessibleContext().setAccessibleName("Parola");
            JButton save = new JButton("Kaydet");
            save.addActionListener(e -> System.out.println("JAVA saved"));
            p.add(name);
            p.add(secret);
            p.add(save);
            f.add(p);
            f.pack();
            f.setVisible(true);
        });
    }
}
